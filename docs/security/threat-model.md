# Threat model

[Español](threat-model.es.md) · [Security](../../SECURITY.md)

## F1 — surface today

`radixd` supervises the official Java node and gives it an operator CLI, an admin socket and an
MCP server. Each input below says who can reach it and what stops misuse.

| Input | Who controls it | Handling | Tests |
|---|---|---|---|
| `radixd.toml` | the operator (or whoever can write the config directory) | parsed by `toml`, unknown keys and values refused, schema version checked; values never reach a shell; nothing executed | fuzz (`config/src/fuzz_tests.rs`) |
| `RADIXD_<SECTION>__<KEY>` environment | the operator, systemd, containers | only known keys accepted; errors name the variable, never its value | unit |
| command line | the local user | fixed command set; unknown commands exit 2; actions that open APIs to the network or replace data need `--yes` | unit, integration |
| admin socket `radix/admin/1` | local processes that can open the socket | created `0600` (the node's user and root only); the caller's uid/pid come from the kernel (`SO_PEERCRED`), never from the request; each client gets one line of at most 4 KiB and 200 ms in all to send it; the socket never waits on a client (connections are non-blocking, each pass reads only what has arrived, a whole line is always answered, and at most 64 unfinished connections are kept, the oldest dropped first), so slow clients, however many, do not delay supervision: with 32 trickling clients `status` answers in 1 ms and SIGTERM stops radixd in 0.11 s (`tests/memory_budget.rs`, `bench/probes/admin_slow_clients.py`); exact shape checked; settings are dangerous unless allow-listed, and dangerous ones need root; every action is appended to a `0600` audit log **before** it runs, and refused if that write fails; the log is rotated at 8 MiB with one older file kept, so a flood of refused requests cannot fill the disk | fuzz (`admin-core/src/fuzz_tests.rs`), unit, integration (`tests/actions.rs`) |
| MCP on stdio | the AI agent the operator started | lines capped at 64 KiB, arguments at 1 KiB; read tools return counts and summaries only (no peer addresses); action tools only *ask* the admin socket (`config_set` is offered only where radixd can write `radixd.toml`), so the service applies the same tiers and audit as for the CLI | fuzz (`mcp/src/fuzz_tests.rs`), official MCP inspector |
| metrics listener (TCP) | local processes (loopback) | loopback only: any other bind address is refused when the config is checked; request head capped, timeouts per client; serves only counters, never configuration or secrets | unit |
| HTTPS downloads (`init`, `update`, `snapshot fetch`) | the release host, or a snapshot publisher | curl limited to `--proto =https` (and `file:` for local snapshots), TLS ≥ 1.2; node releases checked against sha256 sums compiled into radix-cli; release JSON and snapshot manifests are untrusted text | fuzz (`cli/src/parser_fuzz_tests.rs`) |
| snapshot archive | whoever published it | sha256 checked before use; listed before unpacking and refused if any entry is outside `state_manager/` (absolute paths, `..`); unpacked with `--no-same-owner`; never carries peers, the safety store, keys or settings; the previous database is kept and restored if the node does not come back healthy | fuzz, unit, VM test |
| keystore password | the operator at each start | read through `systemd-ask-password` or a credential file; never in `radixd.toml`, logs, metrics or `status`; never an argument. By default it reaches the official node the only way that node reads it, in its environment (`RADIX_NODE_KEYSTORE_PASSWORD`), readable by the node's user and root through `/proc/<pid>/environ`; with `[java] keystore_password_file = true` and the fork's node it is passed as a path to the credential file instead (`RADIX_NODE_KEYSTORE_PASSWORD_FILE`), so it is in no environment. The service disables core dumps (`LimitCORE=0`), so a crash does not write it to disk | unit, integration |
| the service itself (`radixd systemd unit`, `init`) | a compromised node or radixd process | runs as the node user (`init` makes one of its own; `import`, shared-ledger mode and an existing `--user` reuse one, so `RemoveIPC=true`, which deletes every System V and POSIX IPC object of the user on each stop, is set only when the user is the node's alone: made by `init`, or `systemd unit --exclusive-user`), no capabilities (`CapabilityBoundingSet=` empty), `NoNewPrivileges`, `ProtectSystem=strict` with `ReadWritePaths` only to the ledger, the node's working folder, the class data archive, the audit log and radixd.toml's own folder, private `/tmp` and devices, kernel, clock, hostname, logs and `/proc` of others hidden, native system calls of `@system-service` only, address families limited to unix, IPv4, IPv6 and netlink, `MemoryMax=90%`, no core dumps; `systemd-analyze security` rates it 1.6 (was 7.5), with or without `RemoveIPC`. `MemoryDenyWriteExecute` and `ProcSubset=pid` are left out because the JVM needs them | unit (`systemd_cmd_tests.rs`, `RemoveIPC` in `init_cmd_tests.rs` and `init_shared_tests.rs`), run on a lab node |
| files root edits (`api set`, `config set`, `update`) and downloads root unpacks (`update`, `snapshot fetch`) | a compromised node, whose user may write beside them | `init` gives the folder that holds them to root; the node writes only in `ledger` and `work` inside it. A file is replaced through a new temporary file (`O_EXCL`, after removing whatever has its name) whose owner and permissions are set on the open file, and a file that is a link is refused, so nothing planted in the folder leads root's write elsewhere. `doctor` warns about a folder an older `init` gave to the node's user and says how to change it (root's, with the sticky bit) | unit (`whole_file_tests.rs`, `init_cmd_tests.rs`, `doctor_env_tests.rs`) |
| node `.config` and environment file | the operator | read for paths and ports only; `import` reads the unit babylon-nodecli wrote without executing it | unit |
| Core API stream route (N10a, fork) | clients of the Core API (loopback by default) | page size 1–1000 and a byte cap; pruned history answers 410 with the first stored version | live diff against the official stream, fuzzed by requests |
| ledger database (fork) | the node | write-ahead log kept where the official build replays it, so either build can open the other's database without losing writes; radixd also moves logs an earlier fork build left in `state_manager/wal` back before each start and snapshot | RocksDB interoperability tests (fork), integration (`tests/wal_layout.rs`) |

Not exposed in F1: no listener on a public interface by default, no remote MCP, no iroh. Dangerous
actions (shortening history, keys, binaries, public HTTP) are offered only to root on the local
CLI until wallet approval exists (planned for F5).

## Fuzzing: how it is done in F1

The attacker-controlled parsers are fuzzed by deterministic mutation tests that run in every QA
pass on the pinned stable toolchain: valid inputs mutated byte by byte (inserted JSON structure,
path steps, odd numbers, non-ASCII), 20 000 cases per parser by default and more with
`RADIXD_FUZZ_CASES`, each checking that nothing panics and that whatever is accepted keeps its
promise. Covered: `radixd.toml` and its overrides, the MCP JSON-RPC handler, the admin request
line, the snapshot manifest and archive listing, the Core API tip and the release JSON.

Coverage-guided `cargo-fuzz` (libFuzzer) needs a nightly toolchain and is not hermetic, so it is
not a gate in F1. It is added, as a scheduled job beside the mutation tests, with the first parser
of bytes that are larger and binary: the SBOR decoding of the N10a stream in F2 (`ingest`), where
deterministic mutation reaches less of the input space.

## Rules that hold from now on

- Secrets never in `radixd.toml`, logs, metrics or `status`.
- `unsafe` forbidden workspace-wide; any exception budgeted with a `SAFETY:` note.
- Every reader of attacker-controlled bytes gets a fuzz target before it ships.
- Every action that changes the node is decided by the service and audited before it runs.
