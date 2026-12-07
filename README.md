# radix-babylon-node-rust

A single Rust binary, `radixd`, for running a Radix Babylon node without the Babylon Gateway, and
later without the JVM. The same binary, invoked as `babylon-nodecli-rust`, is the administration
CLI.

**Status: phase F0 (scaffolding). Not for use on mainnet.**

## Build and check

```sh
cargo build --release          # target/release/radixd
ln -s radixd target/release/babylon-nodecli-rust
./scripts/qa/all.sh            # every quality gate; writes target/qa/report.json
```

The toolchain is pinned in `rust-toolchain.toml`.

## Configuration

`radixd.toml` is the single source of truth. Two node types, `validator` (consensus only) and
`full`; the rest are options of the full node. Check a file without applying it:

```sh
babylon-nodecli-rust config check radixd.toml
```

```toml
schema_version = 1
network = "stokenet"
node_type = "full"

[iroh]
serve = "private"      # off | private | public

[archive]
enabled = false
destinations = []      # local | archive.org | huggingface | s3
```

Any key can be overridden with `RADIXD_<SECTION>__<KEY>`, e.g. `RADIXD_IROH__SERVE=public`.

## Licence

Radix License 1.0 (`LICENSE`); attributions in `NOTICE`.
