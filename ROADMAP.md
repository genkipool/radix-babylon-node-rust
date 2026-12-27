# Roadmap

[Español](ROADMAP.es.md) · [README](README.md) · [Docs](docs/README.md)

For anyone who wants to know what works today, what comes next and how to tell that it is finished.

Status as of 2026-12-28. The phases go in this order; there are no dates. Nothing here has been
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

✅ done · 🔄 in progress · ⏳ not started

| Phase | Block | What it is |
|---|---|---|
| ✅&nbsp;F0 | A | **Measurements to start from.** What the Java node uses and what the Gateway answers, recorded to compare with later. |
| ✅&nbsp;[F1](docs/phases/F1.md) | A | **One program that runs the node.** `radixd` installs, configures, watches and updates the Java node. |
| ✅&nbsp;[F2](docs/phases/F2.md) | A | **An index to search the ledger.** A database inside `radixd` with the balances, the NFTs, the metadata and the totals of each token. |
| 🔄&nbsp;[F3](docs/phases/F3.md) | A | **An API like the Gateway's.** Wallets, dApps and explorers read balances and send transactions through `radixd`. |
| 🔄&nbsp;[F4](#f4-the-whole-history-as-files) | A | **The whole history as files.** Old transactions are kept outside the node, in files that anybody can check and query. |
| ⏳&nbsp;[F5](#f5-nodes-reached-without-open-ports) | A | **Nodes reached without open ports.** A wallet or an app reaches a node even behind a home router. |
| ⏳&nbsp;[F6](#f6-wallets-and-apps-without-a-central-address) | A | **Wallets and apps without a central address.** The programs people use learn to work with several nodes. |
| ⏳&nbsp;[F7](#f7-the-gateway-switched-off) | A | **The Gateway, switched off.** Everything works for 30 days without it, and the node uses less memory and disk. |
| ⏳&nbsp;[F8](#f8-a-test-bench-to-compare-with) | B | **A test bench to compare with.** The same scenarios and the same failures, against the Java node and against the code in Rust. |
| ⏳&nbsp;[F9](#f9-the-first-pieces-in-rust) | B | **The first pieces in Rust.** Those that do not talk to other nodes, such as the rules that keep a validator from voting twice. |
| ⏳&nbsp;[F10](#f10-syncing-the-ledger-with-rust) | B | **Syncing the ledger with Rust.** Asking other nodes for the missing transactions, until the node is up to date. |
| ⏳&nbsp;[F11](#f11-talking-to-other-nodes-from-rust) | B | **Talking to other nodes from Rust.** The connections and the messages of the Radix network, the same byte for byte. |
| ⏳&nbsp;[F12](#f12-consensus-in-rust) | B | **Consensus in Rust.** The agreement among validators, by votes, on which transactions are committed and in what order. |
| ⏳&nbsp;[F13](#f13-a-node-without-java) | B | **A node without Java.** All of the above together, in a single program in Rust. |
| ⏳&nbsp;[F14](#f14-another-way-to-connect-nodes) | B | **Another way to connect nodes.** Rust nodes will also be able to talk to each other over iroh, the connection of F5. |

What F1 to F3 built, how it was tested and its limits are in their pages. What changes on updating
`radixd` is in the [change log](CHANGELOG.md).

## Block A: no Gateway

Phases F0 to F7. Once they are done, no wallet or app needs the Gateway.

| Phase | What is done |
|---|---|
| **F0**<br>Measurements to start from | The memory, disk and time that the Java node uses are measured, and real requests to the Gateway are recorded with their answers, on mainnet and on Stokenet.<br>**Before:** nobody can prove whether a change helps or harms.<br>**After:** each change is compared with real figures and answers. |
| **[F1](docs/phases/F1.md)**<br>One program that runs the node | `radixd` is created: one program and one configuration file. It downloads and checks the Java node, configures it, starts it, watches its health and restarts it if it fails. It also updates it, makes and checks copies of the ledger (snapshots), and takes over an existing node without losing its keys or its data.<br>**Before:** the Java node is installed, watched and updated with separate tools.<br>**After:** one program does it, and goes back to the previous version if an update fails. |
| **[F2](docs/phases/F2.md)**<br>An index to search the ledger | `radixd` reads each committed transaction from the node, checks it and writes what changes in a database of its own, the index: balances, NFTs, metadata and how much there is of each token. A node that already runs fills the index from its current state, without going over the whole history.<br>**Before:** knowing all that an account holds takes the Gateway and its PostgreSQL.<br>**After:** `radixd` knows it, on the same machine as the node. |
| **[F3](docs/phases/F3.md)**<br>An API like the Gateway's | `radixd` answers the 36 routes of the Gateway in the same format: reading accounts and tokens, simulating a transaction, sending it and following it until it is committed. It is compared with the answers recorded in F0. The operator can open this API to other machines, with limits so that one client does not leave the others without service.<br>**Before:** the index is there, but apps do not know how to ask it.<br>**After:** an app uses it by changing only the URL. |
| **[F4](#f4-the-whole-history-as-files)**<br>The whole history as files | The whole history of the ledger is copied to files that carry the signatures of the validators, and to tables that can be searched. The files are uploaded by themselves to wherever the operator chooses, and `radixd` answers from them what the node has already deleted. A menu on the terminal, opening or closing the API in one step and the documentation of the API also arrive.<br>**Before:** a node cannot give the history it deleted to save disk.<br>**After:** it gives it from the files, and saves the disk. |
| **[F5](#f5-nodes-reached-without-open-ports)**<br>Nodes reached without open ports | Wallets and apps connect to the node over iroh, an encrypted connection that gets through home routers. A way to find nodes and to move to another when one fails is built, and nodes share the history among them. The operator approves dangerous actions from their wallet, and a validator can have a second server that takes over.<br>**Before:** using a node from outside takes open ports, a domain and a certificate.<br>**After:** none of that is needed, and another node is found when one fails. |
| **[F6](#f6-wallets-and-apps-without-a-central-address)**<br>Wallets and apps without a central address | The programs people use are changed to work with several nodes: the Android and iOS wallets, the browser connector, the tools to build dApps and the `radix-community` web. The changes are offered to those who maintain each program.<br>**Before:** all depend on the address of the Gateway: if it fails, they stop working.<br>**After:** each has a list of nodes and moves from one to another by itself. |
| **[F7](#f7-the-gateway-switched-off)**<br>The Gateway, switched off | The node learns to answer the essentials by itself, so the index becomes optional. Validators stop spending on data that only an API needs, and the disk has a limit: history is deleted only once it is exported. In the end, everything is tried for 30 days without the Gateway.<br>**Before:** the Gateway stays on, in case something still needs it.<br>**After:** nothing needs it. |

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

### F7: the Gateway, switched off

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

Phases F8 to F14:

| Phase | What is done |
|---|---|
| **[F8](#f8-a-test-bench-to-compare-with)**<br>A test bench to compare with | A network simulator that always repeats the same failures is built, messages from real Java nodes are recorded, and the node is prepared for the code in Rust to work beside Java without acting.<br>**Before:** there is no proof that the code in Rust does the same as Java.<br>**After:** each difference is seen before it reaches a real network. |
| **[F9](#f9-the-first-pieces-in-rust)**<br>The first pieces in Rust | Four parts of the node that do not talk to other nodes are written in Rust: where proposed blocks are kept, the rules that prevent voting twice, the resending of pending transactions and the configuration. The Java node uses them, and each is compared with its own.<br>**Before:** those parts only exist in Java.<br>**After:** the Java node works with the ones in Rust, which give the same result. |
| **[F10](#f10-syncing-the-ledger-with-rust)**<br>Syncing the ledger with Rust | The part that asks other nodes for the missing transactions and checks them, until the node is up to date, is written in Rust. It is tried with the whole of Stokenet, and its speed is compared with Java's.<br>**Before:** Java asks for the missing transactions.<br>**After:** Rust does it, from zero or from a snapshot. |
| **[F11](#f11-talking-to-other-nodes-from-rust)**<br>Talking to other nodes from Rust | How a node finds the others, how it opens an encrypted connection with them and how it writes and reads their messages is written in Rust, the same byte for byte as Java's. It is tried with real Java nodes and with malformed messages.<br>**Before:** only Java can talk to the other nodes.<br>**After:** so can Rust, and the Java nodes do not notice. |
| **[F12](#f12-consensus-in-rust)**<br>Consensus in Rust | Consensus is written in Rust: how validators agree, by votes, on which transactions are committed and in what order. First it only works out the votes, which are compared with Java's for weeks; then it follows mainnet without voting; then it votes on a private network and on Stokenet.<br>**Before:** only Java works out and signs the votes.<br>**After:** Rust follows mainnet without voting, and votes on a private network and on Stokenet. |
| **[F13](#f13-a-node-without-java)**<br>A node without Java | Once no work goes through Java any more, Java is taken out and a single program is left. The memory is tuned, and it is tried for seven days in a row on Stokenet and on mainnet. The download with Java stays available.<br>**Before:** two programs run, Java and Rust.<br>**After:** one runs, and a full node with its index fits in 4 GB of memory. |
| **[F14](#f14-another-way-to-connect-nodes)**<br>Another way to connect nodes | Rust nodes will also be able to use iroh, the encrypted connection of F5, between themselves. If the other node does not know it, they keep to today's TCP.<br>**Before:** between nodes there are only TCP connections.<br>**After:** there are two ways, and TCP always stays. |

### F8: a test bench to compare with

A simulator that repeats the same failures every time, messages recorded from real Java nodes, and a
way for Rust to run beside Java without acting. **Finished when** the same scenarios run against both.

### F9: the first pieces in Rust

The parts that do not touch the network, called from Java: the store of proposed blocks, the rules
that stop a validator from voting twice, the passing on of pending transactions, and the
configuration. **Finished when** each gives the same results as its Java version. If the rules for
voting ever fail a check, the node stops voting.

### F10: syncing the ledger with Rust

**Finished when** a node syncs Stokenet from nothing and from a snapshot, with its speed compared with Java's.

### F11: talking to other nodes from Rust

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

### F14: another way to connect nodes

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
