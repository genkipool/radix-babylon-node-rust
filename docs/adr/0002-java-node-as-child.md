# 0002 · Block A runs the Java node as a child process

[Español](0002-java-node-as-child.es.md) · [Decisions](README.md)

**Status:** Accepted (F1). Block B (F8–F13) replaces the Java node piece by piece.

## Context

The project has two goals: run a node without the Babylon Gateway (Block A), and later a node
written only in Rust (Block B). Consensus, P2P and the Radix Engine are years of work to rewrite,
and a mistake there costs the network, not just one operator.

## Decision

`radixd run` starts the Babylon node (the official `v1.4.x`, or this project's small, documented
fork of `v1.4.0.0`) as its child process, watches its health through the System API, restarts it
when needed, and on stop gives it 60 s to close before it kills it. Everything radixd adds (index,
API, administration) lives beside it, in Rust. Block B then moves the node's own parts into `radixd`
one at a time, behind the same command line, configuration and data.

## Rejected

- **Rewrite the whole node first**: no useful result until the end, and consensus code that
  has never run on mainnet.
- **Keep the Gateway and only add tools around it**: leaves the PostgreSQL database and the
  second service that the project exists to remove.
- **Two independent systemd services**: radixd could not decide when the node starts and stops,
  and the operator would keep two units in step.

## Consequences

- Operators get the Gateway's removal now, with the consensus code that mainnet already runs.
- The Java node's memory is still paid until Block B; radixd only adds its own, which has its
  own budget test (`crates/cli/tests/memory_budget.rs`).
- The fork must follow each official node release; the additions are kept small for that reason.

## How it is checked

The supervisor's decisions are a pure state machine (`crates/supervisor`: an event in, an
action out), tested without a process, including the 60 s grace (`supervisor/src/tests.rs`).
Starting and stopping a real child process is tested in `crates/cli/tests/`.
