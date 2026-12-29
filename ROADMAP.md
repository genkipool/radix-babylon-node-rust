# Roadmap

[Español](ROADMAP.es.md) · [README](README.md) · [Docs](docs/README.md)

For anyone who wants to know what works today, what comes next and how to tell that it is finished.

Status as of 2026-12-29. The phases go in this order; there are no dates. `radixd` has no published
release yet; the [fork of the Java node](docs/ARCHITECTURE.md#the-java-node-fork) does. What is planned
can change when it is measured.

## Where it goes

Today a wallet, a dApp or an explorer needs the Babylon Gateway: a separate service with a PostgreSQL
database, at an address that everybody depends on. This project puts what they need inside the node,
in two blocks:

- **Block A: no Gateway.** `radixd`, this project's program, starts the Babylon Java node and
  watches over it. It adds an index to search the ledger, an API like the Gateway's, the history as
  files and connections to the node without open ports. The index and the API need this project's
  small [fork](docs/ARCHITECTURE.md#the-java-node-fork) of the node; with the official one there is
  no index and no API: `radixd` installs, watches and updates it, and makes its snapshots.
- **Block B: no Java.** The Java node is replaced piece by piece with Rust, inside the same binary.
  The commands, the configuration and the operator's data stay the same.

In the end there will be two downloads to choose from: with Java, and wholly in Rust.

## What works today

- Install, update, watch and check a node with one program ([F1](docs/phases/F1.md)).
- An index of the ledger: balances, NFTs, metadata and totals, already checked against the hashes of
  the ledger itself and ready to be searched ([F2](docs/phases/F2.md)).
- The 36 routes of the Gateway, to read the ledger and to send transactions: an app only changes the
  address it asks, from the Gateway's to the node's ([F3](docs/phases/F3.md)). For now, the list of
  past transactions reaches back about 30 days; F4 adds the older ones.
- Opening that API to other machines, with limits so that one client does not leave the others without
  service ([guide](docs/guides/open-the-api.md)).
- An MCP server (the way an AI agent calls tools), for an agent to check the node and operate it.

`radixd` is experimental and has not been audited: do not run it on a validator yet.

## The phases at a glance

✅ done · 🔄 in progress · ⏳ not started

<table>
<tr><th>Phase</th><th>What it is</th><th>Progress</th></tr>
<tr><th colspan="3" align="center"><a href="#block-a-no-gateway">Block A: no Gateway</a></th></tr>
<tr><td><a href="docs/phases/F0.md">F0</a></td><td><b>Measurements to start from.</b> How much memory and disk the Java node uses, and what the Gateway answers, recorded to compare with later.</td><td align="center">✅</td></tr>
<tr><td><a href="docs/phases/F1.md">F1</a></td><td><b>One program that runs the node.</b> <code>radixd</code> installs, configures, watches and updates the Java node.</td><td align="center">✅</td></tr>
<tr><td><a href="docs/phases/F2.md">F2</a></td><td><b>An index to search the ledger.</b> A database inside <code>radixd</code> with the balances, the NFTs, the metadata and the totals of each token.</td><td align="center">✅</td></tr>
<tr><td><a href="docs/phases/F3.md">F3</a></td><td><b>An API like the Gateway's.</b> Wallets, dApps and explorers read balances and send transactions through <code>radixd</code>.</td><td align="center">✅</td></tr>
<tr><td><a href="#f4-the-whole-history-as-files">F4</a></td><td><b>The whole history as files.</b> Old transactions are kept outside the node, in files that anybody can check and query.</td><td align="center">🔄</td></tr>
<tr><td><a href="#f5-nodes-reached-without-open-ports">F5</a></td><td><b>Nodes reached without open ports.</b> A wallet or an app reaches a node even behind a home router.</td><td align="center">⏳</td></tr>
<tr><td><a href="#f6-wallets-and-apps-without-a-central-address">F6</a></td><td><b>Wallets and apps without a central address.</b> The programs people use learn to work with several nodes.</td><td align="center">⏳</td></tr>
<tr><td><a href="#block-a-no-gateway">F7</a></td><td><b>Nobody needs the Gateway.</b> Wallets and apps work for 30 days without calling it, and the node uses less memory and disk.</td><td align="center">⏳</td></tr>
<tr><th colspan="3" align="center"><a href="#block-b-the-node-in-rust">Block B: the node in Rust</a></th></tr>
<tr><td><a href="#block-b-the-node-in-rust">F8</a></td><td><b>A test bench to compare with.</b> The same scenarios and the same failures, against the Java node and against the code in Rust.</td><td align="center">⏳</td></tr>
<tr><td><a href="#block-b-the-node-in-rust">F9</a></td><td><b>The first pieces in Rust.</b> Those that do not talk to other nodes, such as the rules that keep a validator from voting twice.</td><td align="center">⏳</td></tr>
<tr><td><a href="#block-b-the-node-in-rust">F10</a></td><td><b>Syncing the ledger with Rust.</b> Asking other nodes for the missing transactions, until the node is up to date.</td><td align="center">⏳</td></tr>
<tr><td><a href="#block-b-the-node-in-rust">F11</a></td><td><b>Talking to other nodes from Rust.</b> The connections and the messages of the Radix network, the same byte for byte.</td><td align="center">⏳</td></tr>
<tr><td><a href="#block-b-the-node-in-rust">F12</a></td><td><b>Consensus in Rust.</b> The agreement among validators, by votes, on which transactions are committed and in what order.</td><td align="center">⏳</td></tr>
<tr><td><a href="#block-b-the-node-in-rust">F13</a></td><td><b>A node without Java.</b> The whole node in a single program in Rust, which uses less memory.</td><td align="center">⏳</td></tr>
<tr><td><a href="#block-b-the-node-in-rust">F14</a></td><td><b>Another way to connect nodes.</b> Rust nodes will also talk to each other over iroh, the encrypted connection of F5, without opening ports.</td><td align="center">⏳</td></tr>
</table>

What F0 to F3 built, how it was tested and its limits are in their pages. What changes on updating
`radixd` is in the [change log](CHANGELOG.md).

## Block A: no Gateway

Phases F0 to F7. Once they are done, no wallet or app needs the Gateway. F4 to F6 have more detail
below the table.

| Phase | What is done | Pro&shy;gress |
|---|---|:---:|
| **[F0](docs/phases/F0.md)**<br>Measurements to start from | The memory, disk and time that the Java node uses are measured, and real requests to the Gateway are recorded with their answers, on mainnet (the real network) and on Stokenet (Radix's test network).<br>**Before:** nobody can prove whether a change helps or harms.<br>**After:** each change is compared with real figures and answers. | ✅ |
| **[F1](docs/phases/F1.md)**<br>One program that runs the node | `radixd` is created: one program and one configuration file. It downloads and checks the Java node, configures it, starts it, watches its health and restarts it if it fails. It also updates it, makes and checks copies of the ledger (snapshots), and takes over an existing node without losing its keys or its data.<br>**Before:** the Java node is installed, watched and updated with separate tools.<br>**After:** one program does it, and goes back to the previous version if an update fails. | ✅ |
| **[F2](docs/phases/F2.md)**<br>An index to search the ledger | `radixd` reads each committed transaction from the node, checks it and writes what changes in a database of its own, the index: balances, NFTs, metadata and how much there is of each token. A node that already runs, with this project's fork, fills the index from its current state, without going over the whole history.<br>**Before:** knowing all that an account holds takes the Gateway and its PostgreSQL.<br>**After:** `radixd` knows it, on the same machine as the node. | ✅ |
| **[F3](docs/phases/F3.md)**<br>An API like the Gateway's | `radixd` answers the 36 routes of the Gateway in the same format: reading accounts and tokens, simulating a transaction, sending it and following it until it is committed. Its answers are compared with those recorded in F0. The operator can open this API to other machines, with limits so that one client does not leave the others without service.<br>**Before:** the index is there, but apps do not know how to ask it.<br>**After:** an app uses it by changing only the URL. | ✅ |
| **[F4](#f4-the-whole-history-as-files)**<br>The whole history as files | The whole history of the ledger is copied to files that carry the signatures of the validators, and to tables that can be searched. The files are uploaded automatically to wherever the operator chooses, and `radixd` answers from them what the node has already deleted. A guided installation, a menu on the terminal, opening or closing the API in one step and the documentation of the API also arrive.<br>**Before:** a node cannot give the history it deleted to save disk.<br>**After:** it answers with the history in the files, and still saves disk. | 🔄 |
| **[F5](#f5-nodes-reached-without-open-ports)**<br>Nodes reached without open ports | Wallets and apps connect to the node over iroh, an encrypted connection that gets through home routers. The way to find nodes, and to move to another when one fails, is built, and nodes share the history among them. The operator approves dangerous actions from their wallet, and a validator can have a second server that takes over if the first one fails.<br>**Before:** using a node from outside takes open ports, a domain and a certificate.<br>**After:** none of that is needed, and another node is found when one fails. | ⏳ |
| **[F6](#f6-wallets-and-apps-without-a-central-address)**<br>Wallets and apps without a central address | The programs people use are changed to work with several nodes: the Android and iOS wallets, the browser connector, the tools to build dApps and the `radix-community` website. The changes are offered to those who maintain each program.<br>**Before:** all depend on the address of the Gateway: if it fails, they stop working.<br>**After:** each has a list of nodes and moves from one to another by itself. | ⏳ |
| **F7**<br>Nobody needs the Gateway | The node learns to answer by itself the most common reads, such as the current state of an account, so the index becomes optional. Validators stop keeping data that only an API needs. To stay within the disk goal, a pruned node, one that keeps only recent history, goes on deleting the old history automatically, and never before checking that there are two copies of it.<br>**Before:** wallets and apps can still turn to the Gateway for whatever a node does not give them.<br>**After:** no wallet or app needs it.<br>**Finished when** the wallets and apps of F6 work for 30 days without one call to the Gateway, and a mainnet node passes seven days within the memory and disk of [the goals](#goals-and-where-they-stand). | ⏳ |

### F4: the whole history as files

A node may delete old history to save disk. With this phase, that history is first kept in files that
anybody can check and query.

- **Export** of the ledger in segments with the validators' signatures. Two nodes write the same
  segment, byte for byte, so anybody can compare the copies of two operators.
- **Tables of transactions, events, balances, metadata and validators**, in Parquet, a format that
  common data tools read, with indexes to search by account or resource.
- **The validators' signatures checked** before a transaction enters the index. Today only the
  ledger's hashes are checked: they show that the data fit together, not that the validators approved
  them.
- **Automatic upload** to a folder, a web server, S3, archive.org or Hugging Face.
- **No node deletes history without first checking that there are two copies of it**, in different
  places. They can be its own copies or other operators', so a pruned node, one that keeps only recent
  history, does not have to export it itself.
- **Questions about old history, answered from those files** when the node no longer keeps it: for
  example, the uptime of a validator since the beginning.
- **A menu on the terminal**, to operate the node without knowing the commands by heart: it opens on
  running `radix-cli`, the command that manages `radixd`, with nothing after it. Also a manual page,
  and more of the commands open to AI agents.
- **The API opened to other machines, or closed, in one step**, without restarting the node.
- **Guided installation with one command:** an assistant asks a few questions and leaves the node
  running. It works on a Linux machine; on Docker, where it writes the `docker-compose.yml` and starts
  the container; and on LXD, Incus or Proxmox, programs that divide one machine into several, where it
  creates an LXC container and installs the node inside.
- **Documentation of the API** for whoever builds an app.

**Finished when** the history of Stokenet and a part of mainnet's are published in this format, an API
answers from them, and the list of validators of a real website works against a node that keeps only
recent history.

### F5: nodes reached without open ports

The connections use [iroh](https://www.iroh.computer): encrypted, straight between two machines even
behind a home router, and, when there is no other way, through a relay: a server in between that
passes on the encrypted data.

- **Read a node from anywhere** without a certificate, a domain or an open port.
- **Find nodes automatically**, and move to another one when one fails.
- **History shared between nodes**, instead of downloaded from one server.
- **A new node starts pruned**: it keeps only about 30 days of history, even on a large disk. Whoever
  wants the whole history chooses it when installing. The node receives an already pruned copy of the
  ledger from other nodes, not from one server, without needing twice the disk. It checks that the data
  in the copy are those the validators signed, and asks the network only for the later transactions. If
  nobody offers a copy, it syncs from the beginning and deletes old history as it goes, here too only
  after checking that there are two copies of it. Whether it then fits on the disk of [a pruned
  node](docs/guides/requirements.md#which-machine-to-choose) is still to be measured. Validators will
  start pruned only once a test shows that deleting history does not make them miss block proposals.
- **Each full node offers the others a pruned copy of its ledger**, over iroh and without depending
  on other services. By default, the node keeps that copy and offers it, if it has disk to spare,
  and with limits so that the downloads do not slow the node down. The operator can make the node
  stop offering the copy. The operator can also have the copy uploaded automatically somewhere else,
  such as a web server or S3: the node announces that address and the others download the copy from
  there. A validator never offers copies, so that it only does consensus.
- **Nodes that join each other without an open port.** Whether those connections work well is still to be
  proven; if they do not, nodes go on joining over TCP, as today.
- **Relays run by the operators themselves**, so as not to depend on other people's servers. The
  wallet can also use them to connect to dApps.
- **Dangerous actions**, such as changing keys or opening the API, **approved in the operator's Radix
  Wallet**, also when an AI agent asks for them from another computer.
- **Creating the validator from the Radix Wallet, with a QR code.** On installing a validator, alone or
  next to a full node, `radixd` waits until the node is up to date and looks whether that validator
  already exists on the network. If it does not, `radixd` offers to create it. It asks for the fee, the
  name, the description, the links and whether other people may delegate to it, and does not go on to the
  next question until the answer is valid. Then it shows a QR code to connect the wallet and sends the
  wallet the transaction, which the operator reviews and signs. Creating the validator does not start it
  validating: activating it is a separate step. The validator can also be created later, from the menu
  on the terminal.
- **Two servers for one validator:** if the first one fails, the second takes over by itself, and the
  two never sign at once.
- **Limits for the Core API**, the Java node's internal API that `radixd` reads, so that it can be
  opened to the local network without one client overloading the node. Today it has none.
- **Apps that wait for new transactions** instead of asking again and again: the node answers when
  there is one. It will be kept only if measuring shows that it is better.

**Finished when** a test wallet and an app read from a node behind a router with nothing open, and go on
with another node when that one is turned off; and a wallet signs for a dApp through an operator's
relay alone, and goes on through another relay when that one is turned off.

### F6: wallets and apps without a central address

The work here is in the programs that people use: the wallets for Android and iOS, the browser
connector, the dApp toolkit, the sign-in check (ROLA), the Rust SDK and the `radix-community` website.
The aim is that each takes a list of nodes, finds others and changes to another by itself.

Most of these programs are not this project's: the changes will be offered to those who maintain them.
If they are not accepted, there will be separate versions, marked as unofficial.

**Finished when** balances, NFTs, staking, history, transfers and sign-in all work on Stokenet and
mainnet with the Gateway blocked, and go on when the node in use is turned off.

## Block B: the node in Rust

The aim is less memory, and one program to look after instead of two. The protocol does not change.

A mistake in consensus can stop a node or split it from the network. So each piece is first compared
with the Java node, and a full node always goes before a validator. A full node only follows the
ledger and does not vote, so it may run on mainnet early; a validator votes on a private network
first, and only then on Stokenet. Voting on mainnet is not planned: there, the Rust node is
meant as a full node that serves wallets and apps, and the validator is tested on Stokenet. For
mainnet validators there is the download with Java, which stays available.

Phases F8 to F14:

| Phase | What is done | Pro&shy;gress |
|---|---|:---:|
| **F8**<br>A test bench to compare with | A network simulator that always repeats the same failures is built, messages from real Java nodes are recorded, and the node is prepared so that the code in Rust does the same calculations alongside Java, only to compare: the node goes on using Java's result.<br>**Before:** there is no proof that the code in Rust does the same as Java.<br>**After:** each difference is seen before it reaches a real network.<br>**Finished when** the same scenarios run against the Java node and against the code in Rust. | ⏳ |
| **F9**<br>The first pieces in Rust | Four parts of the node that do not talk to other nodes are written in Rust: where proposed blocks are kept, the rules that prevent voting twice, the choice of which pending transactions to send again, and the configuration. The Java node uses them, and each is compared with the Java version of the same part. If the voting rules in Rust fail a check, the node stops voting, so as never to vote twice.<br>**Before:** those parts only exist in Java.<br>**After:** the Java node works with the ones in Rust, which give the same result.<br>**Finished when** each gives the same results as its Java version. | ⏳ |
| **F10**<br>Syncing the ledger with Rust | The part that asks other nodes for the missing transactions and checks them, until the node is up to date, is written in Rust. It is tried with the whole of Stokenet, and its speed is compared with Java's.<br>**Before:** Java asks for the missing transactions.<br>**After:** Rust does it, from a snapshot (pruned by default, as in F5) or from nothing.<br>**Finished when** a node syncs Stokenet from nothing and from a snapshot, with its speed compared with Java's. | ⏳ |
| **F11**<br>Talking to other nodes from Rust | How a node finds the others, how it opens an encrypted connection with them and how it writes and reads their messages is written in Rust, the same byte for byte as Java's. This Rust code is tried with real Java nodes and with malformed messages.<br>**Before:** only Java can talk to the other nodes.<br>**After:** so can Rust, and the Java nodes do not notice.<br>**Finished when** the code in Rust writes the same messages that were recorded in F8, talks to real Java nodes and stands up to malformed messages. | ⏳ |
| **F12**<br>Consensus in Rust | Consensus is written in Rust: how validators agree, by votes, on which transactions are committed and in what order. First it only works out the votes, which are compared with Java's for weeks; then it follows mainnet without voting; then it votes on a private network and on Stokenet.<br>**Before:** only Java works out and signs the votes.<br>**After:** Rust follows mainnet without voting, and votes on a private network and on Stokenet.<br>**Finished when** the state of the ledger is the same as Java's after every transaction. | ⏳ |
| **F13**<br>A node without Java | Once no work has gone to Java for 30 days in a row, on Stokenet and on mainnet, Java is taken out and a single program is left. The memory is tuned, and it is tried for seven days in a row on Stokenet and on mainnet. The download with Java stays available.<br>**Before:** two programs run, Java and Rust.<br>**After:** one runs, and a full node with its index fits in 4 GB of memory.<br>**Finished when** a full node with its index, now without Java, passes those seven days within 4 GB. | ⏳ |
| **F14**<br>Another way to connect nodes | Rust nodes will also be able to use iroh, the encrypted connection of F5, between themselves. If the other node does not know it, they keep to today's TCP connection.<br>**Before:** nodes only speak TCP. If the trial in F5 works, iroh carries those TCP connections from one node to another without open ports, but the nodes themselves still speak TCP.<br>**After:** Rust nodes speak iroh directly, without open ports, and TCP always stays as the alternative.<br>**Finished when** two Rust nodes with no open port follow the ledger over iroh with the same state as over TCP, and when iroh is cut they go on over TCP, by connecting to other nodes that do have their port open. | ⏳ |

## Goals and where they stand

| Goal | Today |
|---|---|
| **Memory:** a whole node within 4 GB; if that proves impossible with Java, never over 8 GB | The 4 GB are not met: the Java node alone goes over them while clients read many transactions. The peaks measured for the Java node and for `radixd` add up to less than 8 GB; the test of seven days in a row is part of F7 ([figures](docs/guides/requirements.md#memory)). |
| **Disk:** a node of 70 GB; if that proves impossible, never over 140 GB | Met by a mainnet node that keeps only the last 30 days of history; not met with the whole history ([figures](docs/guides/requirements.md#disk)). |
| **Same answers** as the Gateway | 5,050 of 5,073 requests recorded on mainnet; the other 23 are [explained one by one](docs/phases/F3.md#5-differences-from-the-gateway). |
| **Abuse** by some clients does not leave out the rest | Met in seven hours of attacks on mainnet ([figures](docs/phases/F3.md#4-measurements-before-and-after)). |
| **No Gateway** in any wallet or app | Not yet: wallets and apps still use the Gateway. They stop needing it with F6 and F7. |
| **No Java** in the node | Not yet: the node is still the Java one. It is replaced from F9 to F13. |

## Take part

What helps most now is trying `radixd` on a Stokenet full node and saying what fails:
[install](docs/guides/install.md) · [contribute](CONTRIBUTING.md) · [security](SECURITY.md).
