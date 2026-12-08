# radix-babylon-node-rust

A single Rust binary, `radixd`, for running a Radix Babylon node without the Babylon Gateway, and
later without the JVM. The same binary, invoked as `radix-cli`, is the administration CLI.

> **Experimental. Not for validators.** Phase F1: `radixd` supervises the official Java
> node (v1.4.x) and gives it an operator CLI, an admin socket and an MCP server for AI agents. It
> has run a mainnet full node in a lab, but it has not been audited. Do not run it on a validator
> or on any node you cannot afford to resync.

> **Experimental. No es para validadores.** Fase F1: `radixd` supervisa el nodo
> Java oficial (v1.4.x) y le añade una CLI de operación, un socket de administración y un servidor
> MCP para agentes de IA. Ha funcionado con un nodo completo de mainnet en laboratorio, pero no está
> auditado. No lo uses en un validador ni en un nodo que no puedas permitirte resincronizar.

## What F1 gives / Qué da F1

| | English | Español |
|---|---|---|
| Install | `radix-cli init` builds a node from nothing; `import` reads one that babylon-nodecli runs | `init` crea un nodo desde cero; `import` lee uno que ya gestiona babylon-nodecli |
| Operate | `status`, `doctor`, `node restart\|stop\|start`, `config get\|set`, `api`, `storage status` | las mismas órdenes, con mensajes en español (`LANG=es_ES.UTF-8`) |
| Update | `update check\|apply`, back to the previous release if the node does not come back healthy | vuelve a la versión anterior si el nodo no arranca sano |
| Snapshots | `ledger snapshot create\|verify\|fetch` with a manifest and checksums | con manifiesto y sumas de comprobación |
| Agents | `radixd mcp`: 11 tools; reads are free, actions are audited and refused for dangerous settings | 11 herramientas; las lecturas son libres, las acciones quedan auditadas |

Every action that changes the node (restart, stop, start, a setting) is decided by the service,
written to an append-only audit log before it happens, and refused if the log cannot be written.

Toda acción que cambia el nodo la decide el servicio, se anota antes en un registro de auditoría
solo de añadido, y se rechaza si ese registro no se puede escribir.

Security reports: see [`SECURITY.md`](SECURITY.md). / Vulnerabilidades: ver `SECURITY.md`.

## Build and check

```sh
cargo build --release          # target/release/radixd
ln -s radixd target/release/radix-cli
./scripts/qa/all.sh            # every quality gate; writes target/qa/report.json
```

The toolchain is pinned in `rust-toolchain.toml`.

Release binaries for other machines are built in Ubuntu 22.04, so they need glibc 2.35 at most
(Ubuntu 22.04+, Debian 12+). `ARCH=aarch64` cross-builds for 64-bit ARM (Raspberry Pi 4/5,
ARM servers) and checks the result under qemu-user; it has not yet been run on ARM hardware,
so ARM is not supported yet:

```sh
docker run --rm -e ARCH=aarch64 -v "$PWD":/src:ro -v radixd-build:/cache \
  -v "$PWD/target/dist":/out ubuntu:22.04 bash /src/scripts/build/radixd.sh
```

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
| `public_http` | `true`, `false` (the Gateway-compatible HTTPS port) | `false` |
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

## Development

```sh
git config core.hooksPath .githooks   # pre-commit: secrets, personal data, tracked files, format
```

## Licence

Radix License 1.0 (`LICENSE`); attributions in `NOTICE`. / Licencia Radix 1.0; atribuciones en `NOTICE`.
