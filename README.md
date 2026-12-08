# radix-babylon-node-rust

A single Rust binary, `radixd`, for running a Radix Babylon node without the Babylon Gateway, and
later without the JVM. The same binary, invoked as `radix-cli`, is the administration
CLI.

**Status: phase F0 (scaffolding). Not for use on mainnet.**

## Build and check

```sh
cargo build --release          # target/release/radixd
ln -s radixd target/release/radix-cli
./scripts/qa/all.sh            # every quality gate; writes target/qa/report.json
```

The toolchain is pinned in `rust-toolchain.toml`.

Release binaries for other machines are built in Ubuntu 22.04, so they need glibc 2.35 at most
(Ubuntu 22.04+, Debian 12+). `ARCH=aarch64` cross-builds for 64-bit ARM (Raspberry Pi 4/5,
ARM servers) and checks the result under qemu-user:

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

Radix License 1.0 (`LICENSE`); attributions in `NOTICE`.
