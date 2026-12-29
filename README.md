# radix-babylon-node-rust

[Español](README.es.md) · [Roadmap](ROADMAP.md) · [Changes](CHANGELOG.md) · [Contributing](CONTRIBUTING.md) · [Docs](docs/README.md) ·
[Architecture](docs/ARCHITECTURE.md) ·
[Issues found in the official Gateway and node](docs/OFFICIAL-ISSUES.md) · [Security](SECURITY.md)

For node operators who want to try it, and for reviewers.

A single Rust binary, `radixd`, for running a Radix Babylon node without the Babylon Gateway, and
later without the JVM. The same binary, invoked as `radix-cli`, is the administration CLI.

> **Experimental. Not for validators.** Phases F1 to F3 are done ([roadmap](ROADMAP.md)): `radixd`
> supervises the Babylon Java node (v1.4.x; the index needs this project's small fork, see [The Java
> node fork](docs/ARCHITECTURE.md#the-java-node-fork)) and gives it an operator CLI, an admin
> socket, an MCP server for AI agents, its own ledger index and a Gateway-compatible API, open only
> to this machine unless the operator says otherwise. It runs on a mainnet full node and has served
> a real wallet there, but it has not been audited. Do not run it on a validator or on any node you
> cannot afford to resync.

## What it gives

| Area | Details |
|---|---|
| Install | `radix-cli init` builds a node from nothing; `import` reads one that `babylon-nodecli` runs |
| Operate | `status`, `doctor`, `node restart\|stop\|start`, `config get\|set`, `api`, `storage status` (English and Spanish messages via `LANG`) |
| Update | `update check\|apply`, rolling back to the previous release if the node does not come back healthy |
| Snapshots | `ledger snapshot create\|verify\|fetch` with a manifest and checksums |
| Agents | `radix-cli mcp`: 11 tools; reads are free, actions are audited and refused for dangerous settings |
| Index and API | The node's ledger, verified and indexed by `radixd`; every Gateway route on `127.0.0.1:5208`, and for other machines with `public_http` ([list](docs/phases/F3.md#every-route-of-the-gateway-api)) |

Node operations (`node restart|stop|start`) and every MCP action are decided by the service,
written to an append-only audit log before they happen, and refused if the log cannot be written.
Commands that edit files (`config set`, `api set`, `update`, snapshots) act directly, with the
file permissions of the user who runs them. `systemd start|stop|restart` (root) and `update apply`
restart the node through systemctl, outside the audit log.

Security reports: see [`SECURITY.md`](SECURITY.md).

## Build and check

```sh
cargo build --release          # target/release/radixd
ln -s radixd target/release/radix-cli
cargo test --workspace
```

The toolchain is pinned in `rust-toolchain.toml`.

### The same files as a release

`scripts/build/release.sh` builds the files of a release, which run on Ubuntu 22.04, Debian 12 and newer
systems. It does not install or publish them. It needs an x86_64 machine with git and docker; it does not
use the Rust of that machine. This example leaves the files in the folder `release-files`:

```sh
scripts/build/release.sh release-files
```

| File | What it is |
|---|---|
| `radixd-x86_64` | `radixd` for x86_64 |
| `radixd-aarch64` | `radixd` for 64-bit ARM (aarch64). So far it has only been run in an emulator, not on an ARM machine, so `radixd` does not support ARM yet |

To build only one, write `x86_64` or `aarch64` at the end of the command.

The script builds the commit you have checked out, without the changes that you have not committed. The
same commit always gives the same files, byte for byte. So you can check that the files of a release come
from this code. First go to the commit of the release, with its version, for example `v0.3.0`, in
place of `VERSION`:

```sh
git fetch origin --tags && git checkout --detach VERSION
```

Then run `scripts/build/release.sh release-files`. When each file is finished, the script shows its
`sha256sum`. Each release has a file called `SHA256SUMS`: the line with the same file name must show the
same `sha256sum`.

## Run a node

```sh
sudo target/release/radixd init --network=stokenet --dist=DIR
sudo radix-cli systemd start                        # waits until the node answers
sudo radix-cli status && sudo radix-cli doctor
curl -X POST -H 'content-type: application/json' -d '{}' \
  http://127.0.0.1:5208/status/gateway-status
```

`DIR` is the folder with the Java node fork ([how to get it](docs/ARCHITECTURE.md#the-java-node-fork)).
Until the index is filled for the first time, every API route answers `NotSyncedUpError` (500).
`radix-cli help` lists every command and option.

The [installation guide](docs/guides/install.md) explains each step, the other options, how to move a
node that `babylon-nodecli` runs and how to go back.

## Configuration

`radixd.toml` is the single source of truth. There are two node types, `validator` (consensus only) and
`full`; everything else a node can do, such as serving the API, is an option of the full
node. Check a file without applying it:

```sh
radix-cli config check radixd.toml   # exit 0 valid, 1 valid with warnings, 2 refused
```

```toml
schema_version = 1
network = "stokenet"
node_type = "full"

[index]
api_read_threads = 2   # default: half of the cores
```

Every key, what it does and its default: [Configuration reference](docs/guides/configuration.md).
The API listens only on this machine unless `public_http = true`, which opens a second address with
limits for each client: [how to open it](docs/guides/open-the-api.md). `iroh.*`, `archive.*` and `snapshots.enabled` are accepted and checked today
so that files written now keep working, but they do nothing yet (F4–F5).

## Licence

Radix License 1.0 (`LICENSE`); attributions in `NOTICE`.
