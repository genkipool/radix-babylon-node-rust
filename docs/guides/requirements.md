# What machine a node needs

[Español](requirements.es.md) · [Docs index](../README.md)

CPU, memory, disk and network that the Java node and `radixd` use, for whoever chooses a server.
Every figure was measured on a real node unless it says *estimated* or *not tested*.

## Two programs on one machine

Today a node is two programs, and the machine must hold both:

- **The Java node** follows the network and keeps the ledger. `radixd` starts it and watches it.
- **`radixd`**, in Rust, keeps the index and answers the Gateway-compatible API. A validator runs it
  without the index.

A node written wholly in Rust does not exist yet: see [the last section](#the-node-wholly-in-rust).

## Which machine to choose

| Use | CPU | Memory | Disk (SSD) |
|---|---:|---:|---:|
| Stokenet, validator (no index, no API) | 1 | 8 GB | 40 GB |
| Stokenet, full node with the API | 2 | 8 GB | 40 GB |
| Mainnet, full node with the API, whole history (*estimated*) | 4 | 8 GB | 500 GB |
| Mainnet, full node with the API, pruned to 30 days (*estimated*) | 4 | 8 GB | 80 GB |

What was tested:

- Stokenet, validator: seven days on 1 CPU and 7.7 GiB.
- Stokenet, full node with the API: only in part. An 8 GB virtual machine filled the index and
  answered a wallet.
- Mainnet, full node with the API, whole history: *estimated*. It was measured on a machine with 8
  CPUs and 31 GiB.
- Mainnet, full node with the API, pruned to 30 days: *estimated*. It needs a ledger that is already
  pruned: a first sync keeps the history until it is pruned.

To take into account:

- The memory is above what the programs use, to leave room for the system and its file cache.
- A spinning disk was not tested.
- The project's goal is a whole node within the memory budget of the [roadmap](../../ROADMAP.md)'s
  phase F13. It does not meet it yet: the Stokenet validator measured below goes over it, and so does
  a full node while clients read many transactions.

## Memory

| Program and moment | Measured | On |
|---|---:|---|
| Java node, following mainnet | 3.0 GiB | full node, 24 hours |
| Java node, mainnet, while clients read many transactions | 4.0 GiB on average, 4.3 GiB at the peak | full node, [most of a day](../phases/F3.md#4-measurements-before-and-after) |
| Java node, Stokenet validator | about 4.1 GiB on average, 4.4 GiB at the peak | 7 days |
| `radixd` with the index, following mainnet | 0.1–0.2 GiB | full node |
| `radixd` with the public address under abuse | 1.09 GiB at the peak | full node |
| `radixd` without the index | 6 MiB | laboratory |
| Filling the index the first time, mainnet | 1.2 GiB more at the peak, for an hour and a quarter | full node, 8 CPUs |
| Filling the index the first time, Stokenet | 1.3 GiB more at the peak, for about 3 minutes | virtual machine; the index has more tables since |

So a mainnet node uses about 3.2 GiB while it follows the network, and would reach about 5.4 GiB if
it filled the index while clients read many transactions, or if its public address were abused (the sum
of the two peaks). The index is filled once; it is filled
again only if it is lost, if it falls behind what the node keeps, or after an update of `radixd` that
changes its tables.

These are the figures of the settings that `radix-cli init` writes: a Java heap of 2 GiB, and half a GiB
each for direct memory and for the database cache. The first two rows, both of
mainnet, were measured with twice that cache, so they may be somewhat high. With the official settings, the Java node took
9.2 GiB on the same machine.

They are rounded. How most of them were measured:
[F1 §4](../phases/F1.md#4-measurements-before-and-after) for the Java node,
[F3 §4](../phases/F3.md#4-measurements-before-and-after) for `radixd` on mainnet. The row without the
index and the filling on Stokenet are only here.

## Disk

| What | Mainnet | Stokenet |
|---|---:|---:|
| Ledger of the official Java node, with its own indexes | 819 GB | 35 GB |
| The same ledger, recompressed with the fork's settings | 325 GB | 20 GB |
| The same, pruned to 30 days | 16.4 GB | 8 GB |
| Index of `radixd` | 2 to 3 GB | 1 GB |

- Measured in December 2026, on mainnet at about 575 million versions. The ledger grows by some
  85 million versions a year: about 50 GB a year at the size of the second row (*estimated*).
- The second and third rows need the [fork](../ARCHITECTURE.md#the-java-node-fork). The fork compresses the
  files it writes. Those the official node had already written are compressed separately: how to
  [convert an existing ledger](https://github.com/genkipool/babylon-node/blob/radixd-f2/docs/guides/configuration.md#rocksdb)
  and how to
  [prune it](https://github.com/genkipool/babylon-node/blob/radixd-f2/docs/guides/prune-history.md).
- Pruning deletes history for good. It is off unless the operator turns it on.
- Leave free space: with a full disk the node stops until there is room again.

## CPU

- Following mainnet, the Java node used 0.03 to 0.06 of a core.
- The heaviest route of the API can use half of the machine's cores, which is the limit `radixd` puts
  on its reads by default.
- Filling the index uses up to 8 threads. With fewer CPUs it takes longer; how much on mainnet was
  not tested.

## Network

- Following mainnet: about 40 KB/s in and 31 KB/s out, measured for 90 seconds on a node that no other
  node had connected to. That would be some 190 GB a month (*estimated*); with port 30000 reachable
  from outside it may be more (*not tested*). The first sync and what the API answers come on top.
- Port 30000 (TCP) open to the network, for the other nodes. Nothing else needs to be open, unless you
  [open the API](open-the-api.md).

## System

Linux with systemd. `sudo radix-cli doctor` checks the clock, the memory, the port and the limits of
the machine, and says what to fix.

## The node wholly in Rust

Phases F8 to F13 of the [roadmap](../../ROADMAP.md) replace the Java node with Rust inside `radixd`.
**It cannot be installed yet and nothing of it has been measured.** Its goal is the memory
budget the roadmap gives, and CPU, disk and network no worse than the figures above.
