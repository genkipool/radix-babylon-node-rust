# 0001 · One binary, two names: `radixd` and `radix-cli`

[Español](0001-one-binary.es.md) · [Decisions](README.md)

**Status:** Accepted (F1).

## Context

An operator of the official stack installs and keeps in step three things: the Java node, the
Babylon Gateway with its PostgreSQL database, and `babylon-nodecli` (Python) to manage them.
Each has its own release, its own configuration and its own way to fail.

## Decision

One Rust executable is installed under two names (`ln -s radixd radix-cli`): `radixd` for the
service (`radixd run`, under systemd) and `radix-cli` for the operator's commands. Either name
accepts every command; the name only changes how messages call the program. Node operations (`node
restart|stop|start`) and every MCP action never change the service's state themselves: they send a
request over the admin socket (`/run/radixd/admin.sock`, mode 0600, caller identified by
`SO_PEERCRED`), and the service decides and writes it to its audit log first. Commands that edit
files (`config set`, `api set`, `update`, snapshots, `init`) act directly, with the file permissions
of the user who runs them. `systemd start|stop|restart` (root) and `update apply` restart the node
through systemctl, outside the audit log.

## Rejected

- **A separate CLI** (as `babylon-nodecli`): a second artifact to sign, install and keep at the
  same version as the service.
- **An HTTP admin API**: a listener that could end up on the network; a Unix socket cannot.

## Consequences

- One file to download, verify and roll back; the CLI can never be older than the service.
- Every crate ends up in one binary, so its size and build time are shared costs.
- `node restart|stop|start` works only through the running service; commands that only read files
  (`config check`) also work with the service stopped.

## How it is checked

Gate **Architecture**: `cli` is the only crate of the `app` layer. The socket's mode 0600 is
tested in `crates/cli/tests/run/service.rs`; which caller may ask for what, and the audit log,
in `crates/cli/src/admin_actions_tests.rs`.
