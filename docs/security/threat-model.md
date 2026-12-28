# Threat model

[Español](threat-model.es.md) · [Docs](../README.md) · [Security](../../SECURITY.md)

For security reviewers and operators: every input of `radixd`, who controls it, what stops
misuse, and which test shows it. Inputs with many limits have a short entry in the list and their
details in a section below it.

## F1 surface

`radixd` supervises the Babylon Java node (the official release or this project's
[fork](../ARCHITECTURE.md#the-java-node-fork)) and gives it an operator CLI, an admin socket and an
MCP server.

- **`radixd.toml`.** Controlled by: the operator (or whoever can write the config directory).
  - Handling: parsed by `toml`, unknown keys and values refused, schema version checked; values
    never reach a shell; nothing executed.
  - Tests: fuzz (`config/src/fuzz_tests.rs`).
- **`RADIXD_<SECTION>__<KEY>` environment.** Controlled by: the operator, systemd, containers.
  - Handling: only known keys accepted; errors name the variable, never its value.
  - Tests: unit.
- **command line.** Controlled by: the local user.
  - Handling: fixed command set; unknown commands exit 64 (`EX_USAGE`); `init`, `api set`, `update
    apply`, `ledger snapshot create`, `ledger snapshot fetch`, `systemd unit` and `export` refuse
    an unknown or repeated flag; actions that open APIs to the network or replace data need
    `--yes`.
  - Tests: unit, integration.
- **admin socket `radix/admin/1`.** Controlled by: local processes that can open the socket.
  - Handling: owner-only socket, caller identified by the kernel, bounded per client, every action
    audited first: [details](#admin-socket).
  - Tests: fuzz (`admin-core/src/fuzz_tests.rs`), unit, integration (`tests/actions.rs`).
- **MCP on stdio.** Controlled by: the AI agent the operator started.
  - Handling: lines capped at 64 KiB, arguments at 1 KiB; read tools return counts and summaries
    only (no peer addresses); action tools only *ask* the admin socket (`config_set` is offered
    only where radixd can write `radixd.toml`), so the service applies the same tiers and audit as
    for `node restart|stop|start`.
  - Tests: fuzz (`mcp/src/fuzz_tests.rs`), official MCP inspector.
- **metrics listener (TCP).** Controlled by: local processes (loopback), and web pages through
  the browser.
  - Handling: loopback only, bounded per connection, `Host` checked: [details](#metrics-listener).
  - Tests: unit, slow-client and connection-cap tests (`cli/src/metrics_server.rs`).
- **HTTPS downloads (`init`, `update`, `snapshot fetch`).** Controlled by: the release host, or
  a snapshot publisher.
  - Handling: curl limited to `--proto =https` (and `file:` for local snapshots), TLS ≥ 1.2; node
    releases checked against sha256 sums compiled into radix-cli; release JSON and snapshot
    manifests are untrusted text.
  - Tests: fuzz (`cli/src/parser_fuzz_tests.rs`).
- **snapshot archive.** Controlled by: whoever published it.
  - Handling: sha256 checked before use; listed before unpacking and refused if any entry is
    outside `state_manager/` (absolute paths, `..`); unpacked with `--no-same-owner`; never
    carries peers, the safety store, keys or settings; the previous database is kept and restored
    if the node does not come back healthy.
  - Tests: fuzz, unit, VM test.
- **keystore password.** Controlled by: the operator at each start.
  - Handling: never stored or logged; passed to the node by environment or, with the fork, by file
    path: [details](#keystore-password).
  - Tests: unit, integration.
- **the service itself (`radix-cli systemd unit`, `init`).** Controlled by: a compromised node
  or radixd process.
  - Handling: unprivileged user, no capabilities, read-only system: [details](#systemd-unit).
  - Tests: unit (`systemd_cmd_tests.rs`, `RemoveIPC` in `init_cmd_tests.rs` and
    `init_shared_tests.rs`), run on a lab node.
- **files root edits and downloads root unpacks (`api set`, `config set`, `update`, `snapshot
  fetch`).** Controlled by: a compromised node, whose user may write in the same folder as those files.
  - Handling: links made by another user are not followed; a release always in a folder of root's;
    a snapshot in one too, or downloaded and unpacked by the node's user:
    [details](#files-root-edits).
  - Tests: unit (`whole_file_tests.rs`, `safe_folder_tests.rs`, `init_cmd_tests.rs`,
    `doctor_env_tests.rs`, `node_user_tests.rs`).
- **node `.config` and environment file.** Controlled by: the operator.
  - Handling: read for paths and ports only; `import` reads the unit babylon-nodecli wrote without
    executing it.
  - Tests: unit.
- **Core API stream route (N10a, fork).** Controlled by: clients of the Core API (loopback by
  default).
  - Handling: page size 1–1,000 and a byte cap; pruned history answers 410 with the first stored
    version.
  - Tests: handler tests in the fork (`stream_ledger_transactions_tests.rs`: page size 1–1,000,
    byte cap, 410 below the prune floor); pages compared with the official stream on mainnet.
- **ledger database (fork).** Controlled by: the node.
  - Handling: write-ahead log kept where the official build replays it, so either build can open
    the other's database without losing writes; radixd also moves logs an earlier fork build left
    in `state_manager/wal` back before each start, after each stop and before a snapshot.
  - Tests: RocksDB interoperability tests (fork), integration (`tests/wal_layout.rs`).

Not exposed in F1: no listener on a public interface by default, no remote MCP, no iroh. Dangerous
actions (shortening history, keys, binaries, public HTTP) are offered only to root on the local
CLI until wallet approval exists (planned for F5).

### Admin socket

- Created `0600`: the node's user and root only.
- The caller's uid and pid come from the kernel (`SO_PEERCRED`), never from the request.
- Each client gets one line of at most 4 KiB, and 200 ms in all to send it; the exact shape of the
  request is checked.
- The socket never waits on a client: connections are non-blocking, each pass reads only what has
  arrived, a whole line is always answered, and at most 64 unfinished connections are kept (the
  oldest dropped first). With 32 trickling clients `status` answers in 1 ms and SIGTERM stops
  radixd in 0.11 s (`tests/memory_budget.rs`, `bench/probes/admin_slow_clients.py`).
- Settings are dangerous unless allow-listed, and dangerous ones need root.
- Every action is appended to a `0600` audit log **before** it runs, and refused if that write
  fails. The log is rotated at 8 MiB with one older file kept, so a flood of refused requests
  cannot fill the disk.

### Metrics listener

- Loopback only: any other bind address is refused when the config is checked.
- The request head is capped at 8 KiB and given 2 s in all. Until F2 the 2 s were per read, so a
  client sending a byte every 1.5 s held the single thread and a scrape waited 42 s.
- Each connection has its own thread, at most 16 at once; more are closed at once.
- The same `Host` check as the API (`[metrics] hosts`, see [Web pages](#web-pages-in-the-operators-browser)),
  so a DNS-rebinding page cannot read it.
- It serves only counters, never configuration or secrets.

### Keystore password

- Read through `systemd-ask-password` or a credential file; never in `radixd.toml`, logs, metrics
  or `status`; never a command-line argument.
- By default it reaches the official node the only way that node reads it, in its environment
  (`RADIX_NODE_KEYSTORE_PASSWORD`), readable by the node's user and root through
  `/proc/<pid>/environ`.
- With `[java] keystore_password_file = true` and the fork's node, only the path of the credential
  file is passed (`RADIX_NODE_KEYSTORE_PASSWORD_FILE`), so the password is in no environment.
- The service disables core dumps (`LimitCORE=0`), so a crash does not write it to disk.

### systemd unit

- Runs as the node user. `init` makes one of its own; `import`, shared-ledger mode and an existing
  `--user` reuse one. `RemoveIPC=true` deletes every System V and POSIX IPC object of the user on
  each stop, so it is set only when the user is the node's alone: made by `init`, or
  `systemd unit --exclusive-user`.
- No capabilities (`CapabilityBoundingSet=` empty), `NoNewPrivileges`.
- `ProtectSystem=strict`, with `ReadWritePaths` only to the ledger, the node's working folder, the
  class data archive, the audit log and radixd.toml's own folder.
- Private `/tmp` and devices; kernel, clock, hostname, logs and the `/proc` of others hidden.
- Native system calls of `@system-service` only; address families limited to unix, IPv4, IPv6 and
  netlink.
- `MemoryMax=90%`, no core dumps.
- The `systemd-analyze security` exposure score ([measured in F1 §4](../phases/F1.md#4-measurements-before-and-after))
  is the same with or without `RemoveIPC`.
  `MemoryDenyWriteExecute` and `ProcSubset=pid` are left out because the JVM needs them.

### Files root edits

- `init` gives the folder that holds `node.config`, the environment file, the releases and the
  downloaded snapshots to root. The node writes only in `ledger` and `work` inside it, so it
  cannot put another file in the place of one that root reads or runs.
- A file is replaced through a new temporary file: whatever has its name is removed first and
  never opened (`O_EXCL`), and owner and permissions are set on the open file. Its folder is
  opened one name at a time and held open (`safe_folder.rs`). A file that is a link is refused,
  and so is a link on the way that neither root nor whoever runs the command made. The file must
  still hold the text the change was made from, so a folder swapped while `update` downloads
  a release does not lead root's write, or what root read, to another file.
- An `init` older than this rule gave the folder to the node's user. `doctor` warns about it and
  gives the command that corrects it: the folder becomes root's, with the sticky bit. The node's
  user can still add names to it, so root makes and downloads nothing there: the next rule.
- Before root downloads a release or a snapshot, or writes a node's files, radix-cli looks at the
  folder, at every folder above it and at every link on the way, for one the node's user could
  change: it owns it, or its group or anybody can write in it (`safe_folder.rs`). Root looks by
  itself and asks no process of that user, which could answer anything; what cannot be looked at
  counts as open. If one is open, a release goes to a folder of root's beside radixd's state
  folder, a snapshot is downloaded and unpacked by the node's user itself, and `init` writes
  none of the node's files until the folder it names is closed. `init` also refuses a folder that holds a link
  root did not make. When systemd does not say which user a service runs as, the command stops:
  it does not take it for root.
- babylon-nodecli gives its whole folder in /etc to the node's user. `doctor` warns about each of
  those folders on an imported node.
- A snapshot that the node's user downloaded stays where that user can change it. Its sha256 then
  protects against a damaged or altered download, not against that user, who could replace the
  archive after the check; nothing in it is written with root's rights. A download folder that an
  older radix-cli made as root is not written in: the command says how to hand it over.

## F2 added surface

F2 adds radixd's own index of the ledger and a Gateway-compatible HTTP API served from it.

- **Gateway-compatible API (`[index] api_bind`).** Controlled by: local processes, and web pages
  through the browser.
  - Handling: loopback only, read-only, bounded connections and timers:
    [details](#gateway-compatible-api).
  - Tests: routes compared with the mainnet Gateway (recorded answers), body-reader mutation fuzz
    (`api-compat/src/newtonsoft/fuzz_tests.rs`), slow-head, local-connection and shutdown tests
    (`api-compat/src/serve_tests.rs`, `guard_tests.rs`).
- **web pages in the operator's browser.** Controlled by: any site the operator visits.
  - Handling: can send but not read; `Host` checked against DNS rebinding:
    [details](#web-pages-in-the-operators-browser).
  - Tests: unit (`admin-core/src/host_tests.rs`), HTTP end to end
    (`cli/src/index_service_tests.rs`), config (`index.api_hosts` refused unless host names).
- **N10a stream pages (follow).** Controlled by: the node's Core API, or whatever answers at its
  address.
  - Handling: each page checked before use: starts where asked, no gaps, under the announced top,
    next page exactly when one is left, size cap; a page from an older node build (hex) is named
    as such; the SBOR is decoded and its hashes must rebuild the ledger roots the page states; the
    validators' signatures are not checked yet, so whoever answers at that address is trusted for
    the content; a refused page is reported (once an hour while it repeats) and nothing of it is
    kept.
  - Tests: unit (`ledger-source`), receipt fuzz (`ingest/src/fuzz_tests.rs`), real mainnet pages.
- **node database, read by the seed.** Controlled by: the node.
  - Handling: opened as a read-only RocksDB secondary, its scratch files in a directory of
    radixd's that is deleted after the seed; the seed runs in a child process (`radixd
    index-seed`) that dies with `radixd run` (parent-death signal, and it checks its parent's pid
    before starting), so its memory goes back to the system when it ends.
  - Tests: integration with the mainnet corpus (`real-data-tests.sh`), child-process tests.
- **index directory.** Controlled by: radixd (the service user).
  - Handling: holds public ledger data only, no secrets; under the systemd unit it is inside
    `StateDirectory` with mode 0700; a seed cut short leaves no cursor, and radixd deletes its
    rows before seeding again; so does the first start of a radixd that keeps other tables.
  - Tests: unit (`index-store`), service tests.
- **the node's write-ahead logs (moved by radixd).** Controlled by: radixd.
  - Handling: nothing is moved while another process holds the database's `LOCK` (a running node);
    `run` and `snapshot` say so instead.
  - Tests: unit with a lock-holding child process, integration (`tests/wal_layout.rs`).

### Gateway-compatible API

- This section is about the local address, `[index] api_bind`; the public one is in
  [F3](#f3-added-surface). Loopback only: any other bind address is refused when the config is checked.
- Routes over public ledger data. Only `/transaction/submit` sends anything, a transaction already
  signed.
- At most 1,024 connections, 64 per address other than this machine's. Local clients all share a
  loopback address, so a per-address limit there would be one limit for all of them.
- With every connection taken, a new one gets the place of the oldest of the client with most, in
  the network (/24, or /48 in IPv6) with most. So many addresses of one network do not keep others
  out, and a network with one connection never loses it. Only as many networks as connections fill it.
  `radixd run` tells the operator, once a minute at most.
- A connection is closed after 30 s idle, and a request head must arrive whole within 30 s, as in
  Kestrel, the Gateway's server. Before, `axum::serve` set no timer, so hyper's limit was off and
  a client sending a byte every 2 s stayed connected for good.
- Every answer carries `X-Content-Type-Options: nosniff`.
- Bodies are read by a port of the reference Gateway's JSON reader, nesting capped at 32.

### Web pages in the operator's browser

- A page can send a "simple" cross-site POST (`text/plain`; the reference Gateway takes it too),
  but on this address radixd sends no CORS headers, so the page cannot read the answer.
- DNS rebinding: a page on a name pointed at 127.0.0.1 is same-origin and could read. So a
  request is answered only when its `Host` is this machine (`localhost`, `*.localhost`, a loopback
  address) or a name the operator lists in `[index] api_hosts` (`[metrics] hosts` for the metrics
  listener; `"*"` turns the check off). Any other gets 403 before any route, also while seeding.
- Residual: a page can still send requests that cost CPU, within the connection limits and the
  API's read threads (`[index] api_read_threads`, half of the machine's cores by default), so it
  cannot take the node's CPU.

## F3 added surface

F3 adds the public address, the routes that ask the node and those of the new index tables, and a
prototype of the F4 history export, run by hand.

- **public API address (`public_http`, `[public]`).** Controlled by: anyone who reaches the
  machine.
  - Handling: closed by default; each client (an IPv4 address or an IPv6 /64) and its network have
    a budget of measured thread time, checked before the body is read; a client has 64
    connections, and with all of them taken the network with most gives way; it has three requests
    worked on at once, those it hung up on included, so it never has all four previews; read
    threads and questions to the node are shared out evenly among the clients that ask, so a crowd
    of addresses does not go before the others: those never seen before go one after another and
    whoever was here goes in between, and a long page is worked out a little at each turn; a
    request that waits too long for them gets `503`; an answer counts until it is sent, and the
    memory of everyone's is capped, so reading slowly does not fill the memory; 65,536 budgets
    kept at most, then one shared; 60 s at most per request; `X-Forwarded-For` believed only from
    this machine and the proxies the operator lists; any web page may read the answers, all of
    them public ledger data; no `Host` check, as there is nothing private to reach; HTTPS with the
    operator's certificate (`public.certificate`), 30 s at most to agree on the encryption, and no
    answer in clear while the certificate cannot be used; without a certificate or a proxy that
    adds TLS, anyone on the path can read and change the answers, and `doctor` warns.
  - Tests: budgets, proxies and CORS (`api-compat/src/public_tests.rs`, `public/budget_tests.rs`,
    `public/address_tests.rs`), order and longest wait of the turns
    (`api-compat/src/cost_tests.rs`, `turns_tests.rs`), eleven kinds of abuse against a mainnet
    node (`scripts/qa/abuse.py`), both listeners over real connections, with `curl` for HTTPS
    (`cli/src/index_public_tests.rs`), certificates renewed, cut and mismatched
    (`api-compat/src/tls_tests.rs`).
- **transaction previews (`/transaction/preview`, `/transaction/preview-v2`).** Controlled by:
  local processes, and web pages through the browser.
  - Handling: body capped at 4 MiB and checked before the node is asked; at most four at once, and
    three of those whose request is over 8 KiB, also when the client leaves, so they cannot take
    the node's CPU; 10 s and 64 MiB at most per answer; nothing is signed or sent to the network.
  - Tests: recorded refusals of the mainnet Gateway and a fake node
    (`api-compat/src/http/tests/previews.rs`), client (`cli/src/index_node_tests.rs`).
- **transaction submission (`/transaction/submit`).** Controlled by: local processes, and web
  pages through the browser.
  - Handling: body capped at 4 MiB; signatures, network and epochs checked before the node is
    asked; at most four at once, 4 s each, on threads the index reads do not use; at most five
    attempts in five minutes each time it is submitted; 10,000 transactions remembered and 64 MiB
    of them held, and 64 MiB at most of what the node said of them, the oldest dropped first;
    `radixd` signs nothing, so only what its owner signed can be sent.
  - Tests: recorded refusals of the mainnet and Stokenet Gateways and a fake node
    (`api-compat/src/http/tests/submit.rs`), attempts and limits
    (`api-compat/src/submissions_tests.rs`).
- **transaction status (`/transaction/status`).** Controlled by: local processes, and web pages
  through the browser.
  - Handling: the hash is checked and decoded before the node is asked; at most sixteen questions
    at once, 5 s each, on threads the index reads do not use; when the node does not answer, an
    error and never "unknown".
  - Tests: recorded answers of the mainnet Gateway and node, and a fake node
    (`api-compat/src/http/tests/status.rs`), every status (`api-compat/src/tx_status_tests.rs`).
- **transaction details (`/transaction/committed-details`).** Controlled by: local processes,
  and web pages through the browser.
  - Handling: the hash is checked and decoded before the node is asked; the node is asked only for
    what the request opts into; at most eight questions at once, 10 s each, on threads the index
    reads do not use, and at most four more to find an old transaction's round; an answer of the
    node that does not read is an error, never a partial transaction.
  - Tests: real transactions as the mainnet node and Gateway told them, and a node that answers
    badly (`api-compat/src/http/tests/committed_details.rs`), transactions of every manifest class
    (`manifest/src/classes_tests.rs`).
- **subintent status (`/transaction/subintent-status`).** Controlled by: local processes, and
  web pages through the browser.
  - Handling: the hash is checked and decoded before the index is read; one lookup by key, and the
    node is not asked; a row that does not read is an error and never "unknown".
  - Tests: recorded answers of the Stokenet and mainnet Gateways
    (`api-compat/src/http/tests/subintent_status.rs`), real transactions that commit, fail and
    share a subintent (`indexer/src/subintents_tests.rs`).
- **deposit pre-validation (`/transaction/account-deposit-pre-validation`).** Controlled by:
  local processes, and web pages through the browser.
  - Handling: at most 20 resources, each address checked before the index is read; a few lookups
    by key for each one, and the node is not asked; a row that does not read is an error and never
    "allowed".
  - Tests: recorded answers of the mainnet Gateway, odd requests among them
    (`api-compat/src/http/tests/deposit_check.rs`).
- **transaction stream (`/stream/transactions`).** Controlled by: local processes, and web pages
  through the browser.
  - Handling: filters, addresses, cursor and limit checked before the index is read; at most 100
    transactions a page, and a page ends once it has read a fixed number of index rows, whatever
    its filters, and once its answer takes 32 MiB or it has read 96 MiB from the node, always with
    one transaction at least; at most eight answers of the node wait to be told at once, over all
    requests, and only as text; the node is asked only for the versions found and for what the
    request opts into, with the limits of the transaction details (at most eight questions at
    once, shared with them); up to 48 MiB of the newest transactions are kept, with the starts of
    rounds, one a second, apart from all others, so that whoever reads those does not leave the
    users' to be asked of the node again; an answer of the node that lacks a transaction or does
    not read is an error, never a page with a gap; a page that may miss older transactions says so
    in a header.
  - Tests: real transactions as the mainnet node and Gateway told them, pages, cursors, limits and
    filters (`api-compat/src/http/tests/tx_stream.rs`), what the node is asked for
    (`api-compat/src/http/tests/tx_stream/asked_of_the_node.rs`), and pages of very large
    transactions and many at once (`api-compat/src/http/tests/tx_stream/bounded.rs`).
- **validator list (`/state/validators/list`).** Controlled by: local processes, and web pages
  through the browser.
  - Handling: at most 1,000 validators a page, each read by key, with one page of its metadata;
    the node is not asked; what the index does not hold is an error, never made up.
  - Tests: made-up validators: order, pages, active set and fee changes
    (`api-compat/src/validators_tests.rs`).
- **an entity's schemas (`/state/entity/page/schemas`).** Controlled by: local processes, and
  web pages through the browser.
  - Handling: address, cursor and limit checked before the index is read; at most 20 schemas a
    page, each read by key, after a scan of that entity's own list of hashes; the node is not
    asked; a listed schema the index does not hold, or a row that does not read, is an error.
  - Tests: recorded answers of the mainnet Gateway, odd requests among them
    (`api-compat/src/http/packages/tests.rs`), and real packages with several schemas at past
    versions (`api-compat/src/entity_schemas_tests.rs`).
- **validator uptime (`/statistics/validators/uptime`).** Controlled by: local processes, and
  web pages through the browser.
  - Handling: at most 200 addresses, each checked before the index is read; for each one, at most
    three rows of its epochs, whatever the epochs asked about; the node is asked only to place a
    `from_ledger_state` older than the index's rounds, by bisection, with the limits of the
    transaction details (at most eight questions at once, shared with them); a sum that lacks
    epochs is refused, never given in part.
  - Tests: recorded answers of the mainnet Gateway, odd requests and old starts among them
    (`api-compat/src/http/tests/uptime.rs`), and random epochs against the Gateway's own query
    (`api-compat/src/uptime_tests.rs`).
- **entities by role requirement (`/extensions/entities-by-role-requirement/page` and
  `/lookup`).** Controlled by: local processes, and web pages through the browser.
  - Handling: at most 50 requirements, each address checked before the index is read; at most 100
    entities a page and 20 for each requirement looked up, read in order from where the cursor
    says, and the total from one row; a cursor that does not read starts from the beginning, as in
    the Gateway; the node is not asked; an index that may lack rules refuses, never gives a part;
    a row that does not read is an error.
  - Tests: recorded answers of the mainnet Gateway, odd requests among them
    (`api-compat/src/http/tests/role_requirements.rs`), and mainnet's genesis indexed and compared
    with what the Gateway lists (`api-compat/src/http/packages/tests/asked_badges.rs`).
- **holders of a resource (`/extensions/resource-holders/page`).** Controlled by: local
  processes, and web pages through the browser.
  - Handling: one resource a request, its address checked before the index is read; at most 1,000
    holders a page, read in order from where the cursor says, and the total from one row; a cursor
    whose amount is no number is refused with 400, and any other that does not read starts from
    the beginning, as in the Gateway; the node is not asked; an index that may lack holders
    refuses, never gives a part; a row that does not read is an error.
  - Tests: recorded answers of the mainnet Gateway, odd requests among them
    (`api-compat/src/http/tests/resource_holders.rs`), and mainnet's genesis indexed and compared
    with the balances the Gateway tells (`api-compat/src/http/packages/tests/held.rs`).
- **what an implicit badge stands for (`/extensions/implicit-requirements/lookup`).** Controlled
  by: local processes, and web pages through the browser.
  - Handling: at most 100 requirements, each address checked before the index is read, and only
    the engine's five resources taken; at most one row for each requirement, read by its exact
    key; an id that is no hash stands for nothing, as in the Gateway; the node is not asked; an
    index that may lack badges refuses, never gives a part; a row that does not read, or does not
    fit its resource, is an error.
  - Tests: recorded answers of the mainnet Gateway, odd requests among them
    (`api-compat/src/http/tests/implicit_requirements.rs`), mainnet's genesis indexed and compared
    with the blueprints the Gateway resolves (`indexer/src/implicit_tests.rs`), and the signers of
    real transactions against the engine's own validator (`ledger-types/src/signers_tests.rs`).
- **`export run|verify` (prototype): N10a pages from `--core-api`.** Controlled by: whatever
  answers at that URL.
  - Handling: body capped at 2 GiB, 120 s per request; each page goes through `ledger-source`'s
    checks (starts where asked, no gaps, under the announced top, next page exactly when one is
    left, base64), but is not yet decoded or checked against the signed proofs (F4); a refused
    page stops the run and nothing of it is written.
  - Tests: page mutation and unit (`ledger-source`), fuzz of manifests and segments
    (`history-export/src/fuzz_tests.rs`), unit.
- **`export run|verify`: `manifest.json` and segment files in `--out`.** Controlled by: whoever
  can write that directory (the operator).
  - Handling: manifest parsed by `serde_json`, impossible versions refused, segments only added in
    order; `verify` reads a segment only after its size and SHA-256 match the manifest, because
    the parquet reader panics on some damaged files (parquet 60.2), so a hostile directory is out
    of scope until F4.
  - Tests: fuzz (mutated manifests; mutated segments reported as changed), unit.

## Fuzzing

The attacker-controlled parsers are fuzzed by deterministic mutation tests, on every test run and
on the pinned stable toolchain. Valid inputs are mutated byte by byte: inserted JSON structure, path
steps, odd numbers, non-ASCII. Each parser gets 20,000 cases by default. Each case checks that
nothing panics and that whatever is accepted keeps its promise. `RADIXD_FUZZ_CASES` raises the
number of cases.

They share one seeded generator (`radixd_testdata::fuzz`), so a failing input comes back
on the next run. Covered in F1: `radixd.toml` and its overrides, the MCP JSON-RPC handler, the admin request
line, the snapshot manifest and archive listing, the Core API tip and the release JSON. F2 adds the
N10a pages (`ledger-source`), the receipts and the substates and events inside them (`ingest`), and
the request bodies of the Gateway-compatible API (`api-compat`, 1,000,000 cases checked in 33 s). F3
adds the `export` manifest and segments (`history-export`); its pages go through `ledger-source`.
F3 also covers every route of that API from the request to the answer
(`api-compat/src/http/tests/fuzz.rs`): a good request of each has its values swapped and its bytes
changed, over an index with mainnet's genesis, and no answer may be a 500 or take over 5 s. The
bytes of the transactions people submit are changed too, from real ones of both versions
(`api-compat/src/http/tests/fuzz/transactions.rs`). 300,000 cases of each were checked in under
4 minutes.

Coverage-guided `cargo-fuzz` (libFuzzer) needs a nightly toolchain and is not hermetic, so it runs
apart. It complements the mutation tests for the parsers of larger, binary
input, where deterministic mutation reaches less of the input space. `fuzz/` holds three libFuzzer
targets, run monthly in CI and by hand with
`scripts/qa/fuzz.sh`:

- `receipt`: a receipt's or identifiers' SBOR, then every fact `ingest` takes out of it and every
  byte decoder on each substate it writes.
- `substate`: one substate's bytes straight into those decoders.
- `page`: a `/stream/ledger-transactions` page.

Each corpus is seeded from the real
mainnet pages in `testdata/mainnet` (18 pages, 7,329 transactions: 21,987 receipts, identifiers and
transactions).
First run (2026-12-17, 60 s each): 270,000 receipts, 4 million substates and 2,900 pages, no
finding; a panic planted in `fungible_vault_amount` was found within the minute. `ingest` also
runs under Miri (`scripts/qa/miri.sh`, no undefined behaviour in its tests that do not read the
zstd corpus) and its balance arithmetic under Kani.

## Rules that hold from now on

- Secrets never in `radixd.toml`, logs, metrics or `status`.
- Node operations and every MCP action are decided by the service and audited before they run;
  commands that edit files act with the permissions of the user who runs them;
  `systemd start|stop|restart` (root) and `update apply` restart through systemctl, outside the
  audit log.
