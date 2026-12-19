# radix-babylon-node-rust

[Español](README.es.md) · [Roadmap](ROADMAP.md) · [Docs](docs/README.md) ·
[Architecture](docs/ARCHITECTURE.md) · [Working on this repo](AGENTS.md) · [Security](SECURITY.md)

For node operators who want to try it, and for reviewers.

A single Rust binary, `radixd`, for running a Radix Babylon node without the Babylon Gateway, and
later without the JVM. The same binary, invoked as `radix-cli`, is the administration CLI.

> **Experimental. Not for validators.** Phase F3, in development: `radixd` supervises the
> Babylon Java node (v1.4.x; the index needs this project's small fork, see
> [The Java node fork](docs/ARCHITECTURE.md#the-java-node-fork)) and gives it an operator CLI, an
> admin socket, an MCP server for AI agents, its own ledger index and a Gateway-compatible API on
> loopback. It has run a mainnet full node in a lab, but it has not been audited. Do not run it
> on a validator or on any node you cannot afford to resync.

## What it gives

| Area | Details |
|---|---|
| Install | `radix-cli init` builds a node from nothing; `import` reads one that `babylon-nodecli` runs |
| Operate | `status`, `doctor`, `node restart\|stop\|start`, `config get\|set`, `api`, `storage status` (English and Spanish messages via `LANG`) |
| Update | `update check\|apply`, rolling back to the previous release if the node does not come back healthy |
| Snapshots | `ledger snapshot create\|verify\|fetch` with a manifest and checksums |
| Agents | `radixd mcp`: 11 tools; reads are free, actions are audited and refused for dangerous settings |
| Index and API | The node's ledger, verified and indexed by `radixd`; Gateway read routes on `127.0.0.1:5208` ([list](ROADMAP.md#f3-in-progress-branch-f3-not-yet-published)) |

Node operations (`node restart|stop|start`) and every MCP action are decided by the service,
written to an append-only audit log before they happen, and refused if the log cannot be written.
Commands that edit files (`config set`, `api set`, `update`, snapshots) act directly, with the
file permissions of the user who runs them.

Security reports: see [`SECURITY.md`](SECURITY.md).

## Build and check

```sh
cargo build --release          # target/release/radixd
ln -s radixd target/release/radix-cli
QA_GROUP=lint ./scripts/qa/all.sh   # fast gates; also tests, coverage; report in target/qa/report.json
```

The whole QA (`./scripts/qa/all.sh`) also runs the `local` group, which needs a real-node data
set that is not public (`RADIXD_REAL_DATA`, `RADIXD_RECORDINGS`); the maintainers run it before a
phase closes.

The toolchain is pinned in `rust-toolchain.toml`.

Release binaries for other machines are built in Ubuntu 22.04, so they need glibc 2.35 at most
(Ubuntu 22.04+, Debian 12+). `ARCH=aarch64` cross-builds for 64-bit ARM (Raspberry Pi 4/5,
ARM servers) and checks the result under qemu-user; it has not yet been run on ARM hardware,
so ARM is not supported yet:

```sh
docker run --rm -e ARCH=aarch64 -v "$PWD":/src:ro -v radixd-build:/cache \
  -v "$PWD/target/dist":/out ubuntu:22.04 bash /src/scripts/build/radixd.sh
```

## Run a node

```sh
sudo radix-cli init --network=stokenet --dist=DIR   # or: radix-cli import, for a babylon-nodecli node
sudo radix-cli systemd start                        # waits until the node answers
radix-cli status && radix-cli doctor
curl -X POST -H 'content-type: application/json' -d '{}' \
  http://127.0.0.1:5208/status/gateway-status
```

`DIR` is a build of the Java node fork (see above); `--version=VERSION` downloads the official
release instead, which cannot feed the index. `radixd help` lists every command and option.

## Configuration

`radixd.toml` is the single source of truth. Two node types, `validator` (consensus only) and
`full`; the rest are options of the full node. Check a file without applying it:

```sh
radix-cli config check radixd.toml   # exit 0 valid, 1 valid with warnings, 2 refused
```

| Key | Values | Default |
|---|---|---|
| `schema_version` | `1` | required |
| `network` | `mainnet`, `stokenet`, `localnet` | required |
| `node_type` | `validator`, `full` | required |
| `public_http` | `true`, `false` (open the Gateway-compatible API to the network) | `false` |
| `index.enabled` | `true`, `false` | `true` for `full`, `false` for `validator` |
| `iroh.serve` | `off`, `private`, `public` | `private` |
| `iroh.relay.enabled` | `true`, `false` | `false` |
| `archive.enabled` | `true`, `false` | `false` |
| `archive.destinations` | list of `local`, `archive.org`, `huggingface`, `s3` | `[]` |
| `snapshots.enabled` | `true`, `false` | same as `archive.enabled` |

```toml
schema_version = 1
network = "stokenet"
node_type = "full"

[iroh]
serve = "private"
```

Any key can be overridden with `RADIXD_<SECTION>__<KEY>`, e.g. `RADIXD_IROH__SERVE=public`;
`config check` shows where each value came from. Combinations that work against a node's purpose
(a validator serving others, say) are warned about, never refused.

`public_http`, `iroh.*`, `archive.*` and `snapshots.enabled` are accepted and checked today so
that files written now keep working, but they do nothing yet (F3–F5): the API listens only on
loopback whatever `public_http` says.

## Development

```sh
git config core.hooksPath .githooks   # pre-commit (~10 s): secrets, personal data, tracked files,
                                      # doc links, format; with Rust changes also clippy, lint debt,
                                      # architecture, metrics, copied code, language, stubs
```

The hook needs `gitleaks`, `jq` and `python3`. Rules and gates: [AGENTS.md](AGENTS.md).

## Licence

Radix License 1.0 (`LICENSE`); attributions in `NOTICE`.
