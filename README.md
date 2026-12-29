# radix-babylon-node-rust

[Español](README.es.md) · [Roadmap](ROADMAP.md) · [Changes](CHANGELOG.md) · [Contributing](CONTRIBUTING.md) · [Docs](docs/README.md) ·
[Architecture](docs/ARCHITECTURE.md) ·
[Issues found in the official Gateway and node](docs/OFFICIAL-ISSUES.md) · [Security](SECURITY.md)

`radixd` is a program for running a Radix network node that answers wallets, dApps and explorers by
itself. Today all of them ask the Babylon Gateway, a separate service with its own database. With
`radixd`, an app asks your node the same questions: only the address changes.

Today `radixd` starts and watches the official node, written in Java; later it will replace that node
with code in Rust. The same program, under the name `radix-cli`, is the command that manages the node.
[How the pieces fit, drawn](docs/ARCHITECTURE.md).

It is for operators who want to try it, and for whoever wants to review the code.

> **Experimental. Not for validators.** Phases F1 to F3 of the [roadmap](ROADMAP.md) are done.
> `radixd` works with version v1.4.x of the Java node; to have the API you need [this project's
> fork](docs/ARCHITECTURE.md#the-java-node-fork): the official node with a few changes. `radixd` runs
> on a mainnet full node and has served a real wallet there, but it has not been audited. Do not run
> it on a validator or on any node you cannot afford to resync.

## What it gives

| Area | Details |
|---|---|
| Install | `radix-cli init` creates a node from nothing; `import` prepares the configuration for `radixd` to take over a node that `babylon-nodecli` runs, without changing that node |
| Operate | See how the node is (`status`) and what to fix (`doctor`); stop, start or restart it (`node`); change settings (`config`); see and change where each API listens (`api`), and see the disk space (`storage status`). Messages in English or Spanish, according to `LANG` |
| Update | `update check\|apply`, rolling back automatically to the previous release if the node does not come back healthy |
| Snapshots | Copies of the ledger, so that a node need not sync from the beginning: `ledger snapshot create\|verify\|fetch` makes, checks and downloads them |
| Agents | `radix-cli mcp` gives an AI agent 11 tools to check the node and operate it. Reads need no permission; each action is recorded, and dangerous settings cannot be changed this way |
| Index and API | The node's ledger, verified and indexed by `radixd`; every Gateway route on `127.0.0.1:5208`, and for other machines with `public_http` ([list](docs/phases/F3.md#every-route-of-the-gateway-api)) |

Node operations (`node restart|stop|start`) and every MCP action are decided by the `radixd`
service, which first writes them to a log that can only be added to, and refuses them if it cannot
write there.
Commands that edit files (`config set`, `api set`, `update`, snapshots) act directly, with the
file permissions of the user who runs them. `systemd start|stop|restart` (root) and `update apply`
restart the node through systemctl, without
recording it in that log.

Security reports: see [`SECURITY.md`](SECURITY.md).

## Build and check

You need Rust, installed with [rustup](https://rustup.rs), which downloads the version set in
`rust-toolchain.toml`, and a C++ compiler with libclang: on Debian and Ubuntu,
`sudo apt install build-essential pkg-config clang libclang-dev`.

```sh
cargo build --release          # target/release/radixd
ln -s radixd target/release/radix-cli
cargo test --workspace
```

## Run a node

The machine needs Linux with systemd and Java 17, and [to be big enough](docs/guides/requirements.md).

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

## The same files as a release

`radixd` has no published release yet: for now you have to build it. Once there is one, this is how to
check that its files come from this code.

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
`sha256sum`. Each release will have a file called `SHA256SUMS`: the line with the same file name will have to show the
same `sha256sum`.

## Licence

Radix License 1.0 (`LICENSE`); attributions in `NOTICE`.
