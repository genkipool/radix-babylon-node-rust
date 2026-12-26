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

## Top level

| Key | What it does | Default |
|---|---|---|
| `schema_version` | Version of the file's schema, for migration on upgrade. | `1`, required |
| `network` | `mainnet`, `stokenet` or `localnet`. | required |
| `node_type` | `validator` (consensus only) or `full`. | required |
| `public_http` | Opens the Gateway-compatible API to other machines, at `public.bind`. Needs the index. | `false` |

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
Seed: measured in [F3 §4](phases/F3.md#4-measurements-before-and-after); genesis: estimated in [ADR 0005](adr/0005-seed-from-node-db.md).
After an upgrade that changes what the index keeps, `radixd run` empties it and fills it again this
same way; until then every route answers "not synced" (500).

The `Host` check stops DNS rebinding: a web page cannot reach the API through a name that points
at this machine.

## `[public]`: the API for other machines

Read only while `public_http` is `true`. This machine's programs keep using `index.api_bind`, which
has none of these limits.

| Key | What it does | Default |
|---|---|---|
| `public.bind` | `IP:port` the API listens on for other machines. | `[::]:5209`: every address of this machine, IPv4 and IPv6 |
| `public.limits` | Gives each client a share of the work, at most 64 connections and three requests worked on at once. `false` removes all three. | `true` |
| `public.client_work_ms` | Milliseconds of read thread each client gets per second. | an eighth of `index.api_read_threads` (125 for each thread) |
| `public.client_saved_ms` | Milliseconds of read thread an idle client saves up, to spend at once. | ten times `public.client_work_ms` |
| `public.trusted_proxies` | Addresses or networks (`["192.0.2.0/24"]`) of your reverse proxies on other machines. | none |
| `public.certificate` | Absolute path of a PEM file: your name's certificate, then those that vouch for it (certbot's `fullchain.pem`). Goes with `public.private_key`. | none |
| `public.private_key` | Absolute path of the PEM file with the certificate's private key, without a password (certbot's `privkey.pem`). | none |

- **What a request costs is measured**, not estimated: the time it keeps threads reading the index or
  waiting for the node. A client that has spent its share gets `429` and, in `Retry-After`, the
  seconds to wait. At most three of its requests are worked on at once, even if it hangs up; the
  others wait for its own turn, never before anyone else's. A turn lasts until the answer is sent.
  With or without limits, the answers still being sent take a quarter of a GiB at most; past that
  the next one, unless it is small, is refused with `503`.
- **If `public.bind` is taken** when `radixd` starts, it is tried again by itself, from a minute to an
  hour apart, and `radixd run` gives the reason; this machine's programs are answered meanwhile.
- **A client** is an IPv4 address or an IPv6 /64. All the clients of one network (/24, or /48 in
  IPv6) share four times what one client gets.
- **HTTPS** (TLS 1.2 or 1.3) needs `public.certificate` and `public.private_key`; both files must be
  readable by the user `radixd` runs as. They are read again every minute, so a renewed certificate
  is used without a restart. One that cannot be used never replaces one that can; with none usable,
  the public address answers nobody, never in clear, and `radixd run` says why. Opening encrypted
  connections has its own share for each client, a tenth of the other; past it they are closed.
  `doctor` checks both files, and it and `radixd run` warn when the certificate is about to end
  (a fifth of its time left, three weeks at most) or has ended.
- **With certbot**, whose files only root reads, let it hand them over each time it gets or renews
  the certificate. Save this as `/usr/local/sbin/radixd-certificate`, executable, with the user
  `radixd` runs as in place of `radixdlt`, and ask for the certificate once (certbot needs port 80):

  ```sh
  #!/bin/sh
  # Leaves each new certificate where radixd reads it.
  set -e
  install -d -o radixdlt -m 700 /etc/ssl/radixd
  cd "$RENEWED_LINEAGE"
  install -o radixdlt -m 600 fullchain.pem privkey.pem /etc/ssl/radixd/
  ```

  ```sh
  certbot certonly --standalone -d api.example.org \
    --deploy-hook /usr/local/sbin/radixd-certificate
  ```

  Then set `public.certificate` and `public.private_key` to the two files of
  `/etc/ssl/radixd`.
- **Without a certificate it speaks plain HTTP**, and `doctor` warns about it. A reverse proxy with
  the certificate can go in front instead: set `public.bind` to an address only the proxy reaches.
  It speaks HTTP/1.1 only; the same proxy is the way to offer HTTP/2.
- **Behind a reverse proxy**, the client is the address the proxy adds to `X-Forwarded-For`. A proxy
  on this machine is believed without being listed; one on another machine must be in
  `public.trusted_proxies`, or all its clients share one budget. From anyone else the header is
  ignored.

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
reads them yet (F4–F5 of the [roadmap](../ROADMAP.md)).

| Key | What it will do | Default |
|---|---|---|
| `iroh.serve` | Who the iroh endpoint answers: `off`, `private` or `public`. | `private` |
| `iroh.relay.enabled` | Runs the operator's own iroh relay. | `false` |
| `archive.enabled` | Keeps, exports and serves full history. | `false` |
| `archive.destinations` | Where history and snapshots go: `local`, `archive.org`, `huggingface`, `s3`. | `[]` |
| `snapshots.enabled` | Takes automatic snapshots. | same as `archive.enabled` |

Combinations that work against a node's purpose (a validator serving others, say) are warned
about, never refused.
