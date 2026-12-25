# Configuration reference

[Español](CONFIGURATION.es.md) · [Docs index](README.md)

Every key of `radixd.toml`, what it does and its default. `radix-cli init` and
`radix-cli import` write a working file; this page is for changing it by hand.

`radixd.toml` is the single source of truth. Check a file without applying it:

```sh
radix-cli config check radixd.toml   # exit 0 valid, 1 valid with warnings, 2 refused
```

`config check` prints every key with its value and where it came from (file, environment or
default). Any key can be overridden with `RADIXD_<SECTION>__<KEY>`, for example
`RADIXD_INDEX__API_READ_THREADS=2`. A key the schema does not know is refused.

A gate keeps this page in step with the code (`scripts/qa/config-docs.py`): every key of the
schema has a row, every row is a key, and each constant of `crates/config/src/model/defaults.rs`
is in its key's row. The test `crates/config/tests/docs_defaults.rs` compares every default below,
the computed ones too, with what the code uses for a minimal `full` and `validator` file.

## Top level

| Key | What it does | Default |
|---|---|---|
| `schema_version` | Version of the file's schema, for migration on upgrade. | `1`, required |
| `network` | `mainnet`, `stokenet` or `localnet`. | required |
| `node_type` | `validator` (consensus only) or `full`. | required |
| `public_http` | Opens the Gateway-compatible API to the network. No effect yet. | `false` |

## `[index]`: radixd's index and the Gateway-compatible API

| Key | What it does | Default |
|---|---|---|
| `index.enabled` | Keeps the index and serves the API. | `true` for `full`, `false` for `validator` |
| `index.dir` | Where the index lives. | `/var/lib/radixd/index` |
| `index.api_bind` | `IP:port` the API listens on. Loopback only: any other address is refused. | `127.0.0.1:5208` |
| `index.api_hosts` | `Host` names the API answers besides this machine's own; `"*"` answers any. | none |
| `index.api_read_threads` | Most threads the API reads the index on, 1 to `512`. | half of this machine's cores, at least 1 |
| `index.start` | How an empty index is filled: `seed` or `genesis`. | `seed` |

`seed` reads the node's own database at its current version, then follows the tip. `genesis`
streams every transaction through the Core API and needs a node that kept its whole history.
Seed: measured in [F2 §4](phases/F2.md#4-measurements-before-and-after); genesis: estimated in [ADR 0005](adr/0005-seed-from-node-db.md).

The `Host` check stops DNS rebinding: a web page cannot reach the API through a name that points
at this machine.

## `[java]`: the Java node `radixd` runs as its child

| Key | What it does | Default |
|---|---|---|
| `java.dist_dir` | The node's distribution directory (holds `bin/core`). | written by `init` |
| `java.config_file` | The node's own `.config` file, passed as `-config=`. | written by `init` |
| `java.environment_file` | Read like systemd's `EnvironmentFile=`: JVM options, RocksDB tuning. | written by `init` |
| `java.health_url` | The node's System API health URL. Keep it on this machine's loopback address: `radixd` restarts a node it cannot reach, and a network address can go away while the node runs. | `http://127.0.0.1:3334/system/health` |
| `java.stop_grace_seconds` | Seconds a stopping node gets before it is killed. | `60` |
| `java.class_data_archive` | JVM class data archive (AppCDS): made on one run, used on the next to start faster. | unset: none; `init` writes `/var/lib/radixd/classes.jsa` |
| `java.working_dir` | Where the node's relative paths (such as `logs/`) start. | unset: `java.dist_dir` |
| `java.keystore_password_credential` | The keystore password as a systemd credential file. | written by `init` |
| `java.keystore_password_file` | The node reads the credential file itself. Only the radixd fork of the node can. | unset: `false` |
| `java.keystore_password_prompt` | The password is typed at each start instead of kept. | unset: `false` |

`keystore_password_prompt` and `keystore_password_credential` exclude each other: `config check`
refuses both at once. With neither, the environment file holds the password.

## `[admin]`: the local administration socket

| Key | What it does | Default |
|---|---|---|
| `admin.socket` | Unix socket the CLI and MCP talk to, created with mode 0600. | `/run/radixd/admin.sock` |
| `admin.audit_log` | Append-only record of every action asked over the socket. An action that cannot be recorded is refused. | `/var/lib/radixd/admin-audit.jsonl` |

## `[metrics]`: the Prometheus endpoint

`radixd` serves its own metrics followed by the Java node's.

| Key | What it does | Default |
|---|---|---|
| `metrics.enabled` | Serves the endpoint. | `true` |
| `metrics.bind` | `IP:port` it listens on. Loopback only, until the endpoint can ask for a token. | `127.0.0.1:3338` |
| `metrics.hosts` | `Host` names it answers besides this machine's own; `"*"` answers any. | none |

## Keys with no effect yet

These keys are accepted and checked today, so that files written now keep working, but nothing
reads them yet (F3–F5 of the [roadmap](../ROADMAP.md)). `public_http` (top level) has no effect yet
either: the API stays on loopback whatever it says.

| Key | What it will do | Default |
|---|---|---|
| `iroh.serve` | Who the iroh endpoint answers: `off`, `private` or `public`. | `private` |
| `iroh.relay.enabled` | Runs the operator's own iroh relay. | `false` |
| `archive.enabled` | Keeps, exports and serves full history. | `false` |
| `archive.destinations` | Where history and snapshots go: `local`, `archive.org`, `huggingface`, `s3`. | `[]` |
| `snapshots.enabled` | Takes automatic snapshots. | same as `archive.enabled` |

Combinations that work against a node's purpose (a validator serving others, say) are warned
about, never refused.
