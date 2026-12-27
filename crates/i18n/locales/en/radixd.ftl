# Text a person reads, in English. Every message here exists in every other catalog too.
version = { $name } { $version }
usage =
    Usage: { $name } <command>
      version                 show the version
      config check <file>     check radixd.toml without applying it
      config get <key> [file]          show a setting and where it comes from
      config set <key> <value> [file]  change a setting (checked first)
      run [file]              run the node (service)
      init --network=stokenet|mainnet --dist=DIR|--version=VERSION [--type=full|validator] [--indexes=on|off] [--dir=DIR] [--host-ip=IP] [--user=NAME] [--tpm2|--ask-password]
                              a new node from nothing (as root): user, files, credential and unit
      systemd start|stop|restart [--type=full|validator]  the radixd service; start waits until the node answers
      systemd unit [--user=NAME] [--exclusive-user] [file]  print the hardened systemd unit for radixd
      import [--unit=FILE]    print a radixd.toml for a node babylon-nodecli runs under systemd
      key info [file]         the node's public key and address, to register it as a validator
      doctor [--json] [file]  check the installation and the machine, say what to fix (changes nothing)
      doctor --report <out> [file]  write a diagnostic file to ask for help, without secrets, IPs or identifiers
      status [--json] [file]  the running node's state (exit 0 healthy, 1 warning, 2 critical)
      node restart|stop|start [file]  restart the Java node, stop it and keep it stopped, or start it again (radixd keeps running; recorded in the audit log)
      storage status [--json] [file]  ledger free space and how far history pruning has got
      api [file]              where each API listens, and whether the network can reach it
      api set <api> <IP[:port]> [--yes] [file]  move an API (core, system, prometheus, engine_state, metrics); opening one to the network needs --yes
      update check [file]     the node's version against the latest official release
      update apply <version> [--yes] [file]  install a release beside the running one and switch to it; back to the previous one if the node does not come back healthy
      ledger snapshot create <folder> --yes [file]  pack the node's database with a manifest (stops the node while packing)
      ledger snapshot verify <manifest>  check an archive against its manifest and that it holds only the database
      ledger snapshot fetch --from=URL [--sha256=HEX] [--yes] [file]  download and check a snapshot; with --yes, put it in place of the database
      export run --core-api=URL --network=NAME --out=DIR [--max-segments=N] [--retries=N]  write the ledger history as Parquet segments with a manifest (resumes where it stopped)
      export verify --out=DIR [--core-api=URL --network=NAME [--allow-pruning=FILE]] [--sample=N]  check the segments against the manifest, and against the node if asked
      mcp [file]              MCP server for agents on stdin/stdout (status, doctor, settings and audited node actions)
unknown-command = Unknown command: { $command }. Run "{ $name } help" for the list.
arg-not-text = An argument is not valid text (UTF-8). Nothing was done.
env-not-text = The environment variable { $name } is not valid text (UTF-8). Fix or unset it.
read-not-found = Could not read { $path }: the file does not exist.
read-permission-denied = Could not read { $path }: permission denied.
read-not-text = Could not read { $path }: it is not UTF-8 text.
read-other = Could not read { $path }.
config-error-syntax = { $path } is not valid TOML at line { $line }, column { $column }. Nothing was changed; fix the file and check it again.
config-error-unknown-key = { $path } has a key this version does not know: { $key }. Nothing was changed; check its spelling.
config-error-missing-key = { $path } does not set { $key }, which has no default. Nothing was changed; add it to the file.
config-error-bad-value = The value of { $key } ({ $origin }) is not valid. Nothing was changed; the accepted values are in docs/guides/configuration.md.
config-error-bad-value-unlocated = { $path } has a value that is not valid. Nothing was changed.
config-error-unknown-override = The environment variable { $name } names no setting. Nothing was changed; fix or unset it.
config-error-override-hits-value = The environment variable { $name } reaches into a setting the file holds as a single value. Nothing was changed.
config-error-schema = { $path } uses settings version { $found }, but this program reads version { $supported }. Nothing was changed; update the program.
config-ok = { $path } is valid.
config-origin-file = file
config-origin-env = environment
config-origin-default = default
config-warnings = { $count ->
    [one] One combination deserves a look (the node will still start):
   *[other] { $count } combinations deserve a look (the node will still start):
}
warning-validator-index = Validator with indices on: more disk and memory on the machine that must not miss proposals. Full nodes answer queries.
warning-validator-serves-public = Validator serving others: reads, preview and sync compete with consensus. Serve from a full node.
warning-validator-public-http = Validator with public_http on: it opens a port on the machine that must not miss proposals.
warning-validator-archive = Validator with the Archive option: full history belongs on a full node.
warning-validator-relay = Validator running a relay: relay traffic competes with consensus.
warning-validator-snapshots = Validator taking snapshots: disk and network work that competes with consensus.
warning-serve-without-index = Serving others without indices: only preview, the light protocol, subscriptions and sync are offered.
warning-http-without-index = public_http on without indices: the Gateway-compatible routes would have nothing to read.
warning-http-in-clear = public_http without a certificate: anyone on the way can read and change what the API answers. Set [public] certificate and private_key, or your reverse proxy's address in trusted_proxies.
warning-destinations-unused = Upload destinations are set but the Archive option is off, so nothing is uploaded.
warning-archive-without-destination = Archive option on with no destination: history stays on this machine only.
run-no-dist-dir = { $path } does not say where the Java node is: set [java] dist_dir.
run-no-config-file = { $path } does not say which node configuration to use: set [java] config_file.
run-env-file-line = Line { $line } of the environment file named in { $path } is not NAME=value.
run-cannot-start = Could not start the Java node ({ $program }): { $reason }. It is tried again by itself; the same reason is told at most once an hour.
run-reason-missing = it or its working folder does not exist
run-reason-permission = the service user may not run it or open its working folder (check the owner and mode of the program and of the folders above it, and that its disk is not mounted noexec)
run-reason-other = the system refused to run it ({ $detail })
run-wal-moved = Moved { $count } write-ahead log files from state_manager/wal back into state_manager, where every node build replays them.
run-wal-in-use = The Java node was not started: another process has the node database in { $path }/state_manager open (its LOCK is held). Is another node or radixd using the same .config? Stop it, or name another db.location. It is tried again by itself; the same reason is told at most once an hour.
run-wal-conflict = The Java node was not started: a write-ahead log is both in { $path }/state_manager/wal and in { $path }/state_manager, and only you can tell which copy is current. Move the stale one away. It is tried again by itself; the same reason is told at most once an hour.
run-wal-unread = The Java node was not started: the write-ahead log files of { $path }/state_manager could not be looked at or moved ({ $reason }). It is tried again by itself; the same reason is told at most once an hour.
run-wal-left = The Java node is stopped, but its write-ahead log could not be put back in { $path }/state_manager ({ $reason }). Do not open this database with another node build until radixd has started it again: the newest writes would be lost.
run-wal-left-in-use = another process has the database open
run-wal-left-both = a log is in both folders, state_manager and state_manager/wal, and only you can tell which copy is current
run-started = Java node started (process { $pid }).
run-exited = The Java node is not running. Restarting in { $seconds } s (restart { $restarts }).
run-version = radixd { $version } starts.
run-stopped = radixd has stopped.
run-ended = The Java node has stopped, as radixd told it to ({ $how }).
run-ended-alone = The Java node has ended without radixd telling it to ({ $how }).
run-end-code = exit code { $number }
run-end-signal = signal { $number }
run-end-killed = killed with signal { $number }, and not by radixd: if nobody did it, the system most likely ran out of memory (check with "journalctl -k")
run-hung = The Java node had been working and has not told its health for { $minutes } min: it is stopped and started again.
run-stopping = Stopping the Java node.
run-admin-action = Done, asked over the administration socket by user { $uid }: { $method }.
run-admin-accepted = User { $uid } asked for { $method } over the administration socket; radixd accepted it.
run-admin-nothing = User { $uid } asked for { $method } over the administration socket; there was nothing to do (node: { $phase }).
run-admin-refused = User { $uid } asked for { $method } over the administration socket and it was not done. { $reason }
run-no-audit = Could not write the audit record { $path } ({ $reason }), so the action asked over the administration socket was not done.
run-killed = The Java node did not stop within { $seconds } s ([java] stop_grace_seconds), so radixd killed it.
run-health-starting = The Java node does not answer its health check at { $url } yet ({ $reason }); that is normal while it starts.
run-health-up = The Java node answers and is up to date with the network.
run-health-syncing = The Java node answers and is catching up with the network.
run-health-out-of-sync = The Java node answers, but it is behind the network.
run-health-pre-genesis = The Java node answers, but it is still before the genesis.
run-health-unknown = The Java node answered its health check with something this radixd does not know.
run-health-refused = Something answers the health check at { $url }, but with HTTP status { $status }, so the state of the node is not known. Check [java] health_url.
run-health-silent = The Java node has been running for { $minutes } min and has not told its health at { $url } yet ({ $reason }). radixd leaves it running and keeps asking.
run-health-unreachable = The Java node has stopped answering its health check at { $url } ({ $reason }).
run-no-signals = The system does not let radixd listen for the stop signals ({ $reason }), so it does not start.
write-permission-denied = Could not write { $path }: permission denied. Nothing was changed.
write-redirected = { $path } is not a file, or a link that neither root nor you made is on the way to it: following it could change another file. Nothing was changed.
write-changed = { $path } changed while the command was working: it is no longer the file that was read. Nothing was changed in it. Look at it and run the command again.
write-other = Could not write { $path }. Nothing was changed.
create-exists = { $path } already exists: choose another name. Nothing was changed.
config-set-done = { $path }: { $key } changed. The previous file is kept as { $path }.bak.
config-set-hidden = Note: the environment variable { $name } overrides { $key }, so the running value does not change until it is removed.
ask-not-running = radixd is not running (nothing answers on { $socket }).
ask-permission-denied = Not allowed to talk to radixd on { $socket }: run as the node's user or with sudo.
ask-no-answer = radixd did not answer on { $socket } in time.
ask-refused = radixd refused the request ({ $code }).
status-phase-waiting = radixd { $version }: the Java node is stopped and will be started again shortly.
status-phase-booting = radixd { $version }: the Java node is starting.
status-phase-running = radixd { $version }: the Java node is running.
status-phase-stopping = radixd { $version }: the Java node is stopping.
status-phase-stopped = radixd { $version }: stopped.
status-phase-held = radixd { $version }: the Java node was stopped by the operator and stays stopped until "node start".
node-done-restart = The Java node is restarting (now { $phase }).
node-done-stop = The Java node is stopping and will stay stopped (now { $phase }). Start it again with "node start".
node-done-start = The Java node is starting (now { $phase }).
mcp-node-unreachable = The node did not answer at { $url }, or answered something unexpected: is it running? (radix-cli status)
admin-refused-not-root = Refused: this setting can only be changed by root on this machine (with sudo, or by editing the file).
admin-refused-no-audit = Refused: radixd could not write its audit record, so it does not act. Check [admin] audit_log and its folder.
admin-refused-config-refused = Refused: the setting or its value is not valid. Nothing was changed.
admin-refused-config-read = Refused: radixd could not read its configuration file ({ $reason }). Nothing was changed.
admin-refused-config-syntax = Refused: the configuration file itself is not valid TOML (line and column { $reason }), so no setting can be changed in it. Nothing was changed.
admin-refused-config-write = Refused: the configuration file could not be written ({ $reason }). Nothing was changed. If the file belongs to root, change it with "radix-cli config set" as root.
admin-reason-changed = it changed while radixd was working
admin-reason-link = it is not a file, or a link another user made is on the way to it
admin-refused-config-hidden = Refused: an environment variable of the service overrides this setting, so changing the file would do nothing.
admin-refused-bad-request = radixd did not understand the request; are radix-cli and radixd the same version?
admin-refused-too-long = Refused: the request is too long.
status-health-up = Health: up to date.
status-health-syncing = Health: catching up with the network.
status-health-out_of_sync = Health: behind the network.
status-health-booting_pre_genesis = Health: before genesis.
status-health-unknown = Health: answered with a state this version does not know.
status-health-unreachable = Health: not answering.
status-pid = Process: { $pid }
status-restarts = Restarts: { $restarts } in { $minutes } min
run-no-socket = Could not open the administration socket { $socket } ({ $reason }); not starting.
run-socket-taken = Another radixd is already running and answers at the administration socket { $socket }, so this one does not start. Use that one, or give each its own [admin] socket.
run-metrics = Metrics at http://{ $bind }/metrics (radixd and the Java node).
run-no-metrics = The metrics are not served: could not listen on { $bind } ({ $reason }). The node runs as usual.
run-index = Index { $dir } open at version { $version } (0 is an empty index); its node is at { $core }. Gateway-compatible API at http://{ $bind }.
run-public = The API is open to other machines at { $scheme }://{ $bind }; each client gets { $work } ms of read thread per second ([public] client_work_ms).
run-public-no-limits = The API is open to other machines at { $scheme }://{ $bind } without limits per client ([public] limits = false): any of them can take all the threads the API reads on.
run-no-public = Could not open the API to other machines at { $bind }: { $reason }. This machine's programs are answered as usual. radixd tries again in { $minutes } min; if another program is to keep that address, change [public] bind and start radixd again.
run-public-new-certificate = The API for other machines uses the new certificate from now on.
run-public-certificate-restored = The certificate files of the API for other machines can be used again; the certificate in use has not changed.
run-public-certificate-kept = The certificate files of the API for other machines cannot be used now: { $reason }. The certificate already loaded stays in use; the files are read again every minute.
run-public-no-certificate = The API does not answer other machines, because its certificate cannot be used: { $reason }. The files are read again every minute, so it starts answering once they are right; this machine's programs are answered as usual.
run-tls-read = { $path } could not be read ({ $reason })
run-tls-no-certificate = { $path } holds no PEM certificate, or one of them is cut or damaged
run-tls-no-key = { $path } holds no PEM private key free of a password
run-tls-unusable = the certificate and the private key do not work together ({ $reason })
certificate-good = The certificate of the API for other machines is good for { $days } more days.
certificate-ending = The certificate of the API for other machines ends in { $days } days and nobody has renewed it: look at what renews it (with certbot, "certbot renew --dry-run"). The new one is used without a restart.
certificate-over = The certificate of the API for other machines is past its end: wallets and web pages refuse it. Renew it; the new one is used without a restart.
certificate-early = The certificate of the API for other machines is not good yet: wallets and web pages refuse it. Is this machine's clock right?
doctor-certificate = The certificate of the API for other machines cannot be used: { $reason }. No other machine is answered unless radixd run already had a good one.
run-no-index-store = Could not open the index { $dir }: { $reason }. The node runs meanwhile without its index and API; radixd tries again in { $minutes } min.
run-no-index-api = Could not open the API at { $bind }: { $reason }. The node runs meanwhile without its index and API; radixd tries again in { $minutes } min.
run-no-index-node-config = Could not read the node's configuration { $path }: { $reason }. Without it the index does not know its node: the node runs meanwhile without its index and API; radixd tries again in { $minutes } min.
run-api-stopped = The API does not answer: the system did not give radixd what it needs to serve it ({ $reason }). The node runs as usual. Start radixd again.
run-index-sync-error = The index does not follow the node now: { $reason }. radixd keeps trying, from the version the index is at; while this lasts, the same error is told at most once an hour.
run-index-pruned = The node has already pruned version { $version }, the next one the index { $dir } needs, so the index cannot catch up. Stop radixd, delete { $dir } and start it again: with [index] start = "seed" (the default) the index is filled from the node's present state; "genesis" needs a node that keeps its whole history. Deleting it loses the history the node no longer keeps. Until then the API answers "not synced".
run-index-overtaken = The node has pruned version { $version }, the next one the index { $dir } needs, before the index, just filled, could catch up. Filling it again now would end the same, so radixd does not. The node has to keep more history; start radixd again after that, and it fills the index once more. Until then the API answers "not synced".
run-index-old-node = the node is an older build than this radixd needs; update the node
run-index-not-served = the node does not serve its ledger to radixd, as the official releases do not; for the API, set java.dist_dir to a build of radixd's node fork, and without it, set enabled = false under [index]
run-index-no-answer = the node did not give a page ({ $detail })
run-index-bad-page = the node's page failed a check and nothing of it was used ({ $detail })
run-index-own-error = the index could not take the node's page ({ $detail })
run-index-not-built = [index] enabled is set, but this radixd was built without the index (feature "index"); the node runs without its index and API.
run-index-seeding = The index is empty: it is being filled from the node's database ({ $node }), which is only read. On mainnet, with 8 CPUs, this takes about 75 min and 1.2 GiB of memory. Until it is done the API answers "not synced".
run-index-waiting = The index waits: the node's database ({ $node }) has nothing to fill it from yet. It is filled as soon as there is; until then the API answers "not synced".
run-index-not-fed = The index is not filled: the node at { $node } does not serve its ledger to radixd, as the official releases do not. The node works; the API answers "not synced". For the API, set java.dist_dir to a build of radixd's node fork; without it, set enabled = false under [index]. The node is asked again by itself.
run-index-catching-up = The index is catching up with the node: version { $version }, { $rate } versions/s.
run-index-seeded = Index filled in { $minutes } min, at version { $version }; now it follows the node.
run-index-still-seeding = The index is still being filled: { $minutes } min so far, { $mib } MiB written.
run-index-in-step = The index has everything the node has (version { $version }) and keeps up with it.
run-api-fault = { $count ->
    [one] One API answer failed with status 500
   *[other] { $count } API answers failed with status 500
} and the message "{ $what }"{ $cause } (trace_id of the first: { $trace }). The same failure is told again at most once a minute.
run-submission-fault = { $count ->
    [one] A transaction could not be given to the node
   *[other] Transactions could not be given to the node { $count } times
}{ $cause }. radixd tries each one up to 5 times, over two and a half minutes, and then gives it up: if the node is not back by then, it has to be submitted again. The same failure is told again at most once a minute.
run-connection-fault = { $count ->
    [one] The API could not take a connection
   *[other] The API could not take { $count } connections
}{ $cause }. It keeps trying. The same failure is told again at most once a minute.
run-connections-full = { $count ->
    [one] A connection came to the API
   *[other] { $count } connections came to the API
} when all it can hold were open. Whoever holds most gives way: one of theirs is closed for each client that holds fewer. Those of this machine and of your proxies are never closed: while they fill it, the rest wait or are turned away. If this goes on, look at how many your proxy opens, if you have one; if not, somebody may be abusing the API. It is told again at most once a minute.
run-fault-ago = { $count ->
    [one] This was { $seconds } s ago.
   *[other] The first of them was { $seconds } s ago.
}
run-index-seed-error = Could not fill the index from { $node }: { $reason }. radixd tries again in { $minutes } min, after deleting what was written; until it is filled the API answers "not synced".
run-index-cleared-leftovers = The index held rows of an earlier filling that did not finish; they were deleted and it starts again.
run-index-cleared-other-format = The index was written by a radixd that kept other tables; it was deleted.
run-index-refilling = The node has already pruned version { $version }, the next one the index { $dir } needs: radixd empties the index and fills it again from the node's present state. What happened before then is no longer in the index. Until it is done the API answers "not synced".
run-index-clear-error = Could not empty the index: { $reason }. radixd tries again in { $minutes } min; until the index is filled the API answers "not synced".
run-index-reopen-error = The index does not open: { $reason }. radixd tries again in { $minutes } min; until then the API answers "not synced".
run-index-no-node-db = The index is empty and [index] start = "seed", but the node's .config sets no db.location: there is nothing to seed from. The index does not follow the node. Set db.location, or [index] start = "genesis", and start radixd again.
systemd-absolute-path = { $path } is relative: give the configuration's absolute path, because systemd starts the service from /.
export-usage = Usage: export run --core-api=URL --network=NAME --out=DIR [--max-segments=N] [--retries=N] | export verify --out=DIR [--core-api=URL --network=NAME [--allow-pruning=FILE]] [--sample=N]
export-segment = Segment { $index }: { $rows } versions, { $mb } MB, { $seconds } s.
export-done = Export up to date: { $segments } segments in the manifest.
export-bad-manifest = { $dir }/manifest.json is not a manifest of this network: nothing was written.
export-cannot-write = Could not write in { $dir }: { $reason }.
export-failed = The export stopped: { $reason }. Run it again to resume from { $dir }/manifest.json.
export-verify-ok = Export verified: { $segments } segments match the manifest (and the node, where asked).
export-verify-failed = Export verification found { $findings } problems in { $segments } segments (listed above).
export-allow-written = Pruning allowed below version { $version }: written to { $path }.
export-allow-needs-node = --allow-pruning needs --core-api and --network: the copy must be checked against the node's own rows first. Nothing written.
export-allow-network = The node is on { $network } but the copy is of { $manifest }. Nothing written.
export-allow-no-start = The copy does not start at version 1, so it cannot stand for the history the node would delete. Nothing written.
run-class-data-use = Starting the node with the class data archive { $path }.
run-class-data-make = The node will write the class data archive { $path } when it stops in order; radixd uses it from its own next start.
run-class-data-off = The class data archive { $path } is not used: { $reason }. The node works the same; it only takes longer to start.
run-class-data-no-java = the java program, its lib/modules or the node's jars could not be looked at ({ $detail })
run-class-data-bad-path = its path is empty or has spaces
run-class-data-not-private = its folder and files must belong to the user radixd runs as, and nobody else may write them
run-class-data-not-written = it could not be prepared ({ $detail })
import-header =
    radixd.toml made by "radix-cli import" from { $unit }. Nothing of the old installation was changed.
    Save it as /etc/radixd/radixd.toml, then install the unit and switch services. The old service stops first, so two processes never run the same key:
      sudo radix-cli systemd unit --user={ $user } /etc/radixd/radixd.toml | sudo tee /etc/systemd/system/radixd.service
      sudo systemctl daemon-reload
      sudo systemctl disable --now { $old } && sudo systemctl enable --now radixd
    To go back:
      sudo systemctl disable --now radixd && sudo systemctl enable --now { $old }
import-header-second =
    { $type } radixd.toml made by "radix-cli import" from { $unit }, to run beside the node already in /etc/radixd/radixd.toml, one at a time. Nothing of the old installation was changed.
    Save it as /etc/radixd/{ $type }.toml and install its unit, which stops radixd.service before it starts (Conflicts=):
      sudo radix-cli systemd unit --user={ $user } /etc/radixd/{ $type }.toml | sudo tee /etc/systemd/system/radixd-{ $type }.service
      sudo systemctl daemon-reload
      sudo systemctl disable --now { $old }
    { $old } stays installed but no longer starts. To run this node instead of the first: radix-cli systemd start --type={ $type }
import-already = radixd already runs a node of this type here ({ $path }), and no unit of the other type was found. Name another one with --unit=FILE.
import-other-network = radixd already runs a node of another network here ({ $path }): a second node must be of the same network.
import-no-unit = No systemd unit runs the node's bin/core in /etc/systemd/system or the package unit folders. Name it with --unit=FILE (for example a unit kept elsewhere, or one that starts the node through a script).
import-several-units = Several units run the node: { $path }. Import first, with --unit=FILE, the one that should start when the machine boots; run import again afterwards and it takes the other one as the second node.
import-no-exec-start = { $path } has no ExecStart in [Service]. Nothing was done.
import-not-the-node = { $path } does not run the node's bin/core, so it is not a Radix node unit. Nothing was done.
import-no-node-config = { $path } has no -config= argument and no WorkingDirectory, so the node's .config cannot be found. Nothing was done.
import-inline-environment = { $path } sets variables with Environment=. radixd reads the node's variables from one file: move them to the EnvironmentFile and run import again.
import-several-environment-files = { $path } has more than one EnvironmentFile. radixd reads one: merge them and run import again.
import-unknown-network = { $path } has no network.id, or one radixd does not know (1 mainnet, 2 stokenet, 240 localnet). Nothing was done.
run-password-twice = { $path } takes the keystore password from a systemd credential, but the environment file (or radixd's own environment) still sets RADIX_NODE_KEYSTORE_PASSWORD. Remove that line, so the password is kept in one place only.
run-no-credentials = { $path } takes the keystore password from a systemd credential, but radixd was not started with it. Start it from the unit "radix-cli systemd unit" prints (it loads the credential), or unset [java] keystore_password_credential.
key-info =
    Node public key: { $key }
    Node address:    { $address }
    To register this node as a { $network } validator, open this link, choose { $network } in the console and sign with your wallet:
      https://radix-community.genkipool.com/en/console/validator-create?publicKey={ $key }
key-info-unreachable = Could not read the node's identity from { $url }. Is the node running? The System API must answer there.
doctor-level-ok = [ok]
doctor-level-warning = [warning]
doctor-level-critical = [critical]
doctor-config-ok = { $path } is valid.
doctor-config-warnings = { $path } is valid but has warnings: run "config check { $path }" to see them.
doctor-no-node-config = { $path } does not name the node's .config ([java] config_file), so the node cannot start.
doctor-apis-loopback = The node's APIs listen only on this machine.
doctor-api-exposed = The { $api } API listens on { $address }, outside this machine. It has no authentication: keep it on 127.0.0.1, or limit who can reach it with a firewall.
doctor-env-private = Only root and the node can read { $path }.
doctor-env-readable = Anyone on this machine can read { $path } (permissions { $mode }), and it may hold secrets. Fix it with: chmod o-rwx { $path }
doctor-env-group = The group { $group }, which is not the node's, can read { $path }, and it may hold secrets. Fix it with: chgrp { $right } { $path }
doctor-folder-above = { $path } belongs to { $owner }, the node's user, and root edits files in a folder inside: whoever controls the node could put another folder in its place. Fix it with: chown root:{ $owner } { $path } && chmod 0750 { $path }. If it is a folder that user needs, such as its home, move the node's files out of it instead.
doctor-folder-owner = { $path } belongs to { $owner }, and root edits files in it: whoever controls the node could replace them. Fix it with: chown root:{ $owner } { $path } && chmod 1770 { $path }. Before adding a second node, init asks to close it further (0750).
doctor-password-in-env = { $path } holds the keystore password in plain text. Move it to a systemd credential ([java] keystore_password_credential) and remove that line.
doctor-disk-ok = { $gb } GB free where the ledger lives ({ $path }).
doctor-disk-low = Only { $gb } GB free where the ledger lives ({ $path }). Free space, or prune.
doctor-disk-unknown = Could not tell how much space is free at { $path }.
doctor-index-present = Index at { $dir }: radixd run follows it from where it stands. If the node has already pruned what the index is missing, radixd run fills it again from the node's present state, or says how if it was not filled that way; this check cannot tell.
doctor-index-will-seed = The index { $dir } is empty: radixd run will seed it from the node's database ({ $node }), read-only, if the node is radixd's fork: an official one cannot feed it (on mainnet, with 8 CPUs, about 75 min and 1.2 GiB; meanwhile the API answers "not synced").
doctor-index-empty-genesis = The index { $dir } is empty and [index] start = "genesis": radixd run will fill it from genesis through the Core API, days on mainnet (~2000 versions/s), and only if the node keeps its whole history. Remove start to seed it from the node's database (about 75 min with 8 CPUs).
doctor-index-no-node-db = The index { $dir } is empty and the node's .config sets no db.location: radixd run will have nothing to seed it from and the index will not follow the node. Set db.location, or [index] start = "genesis".
doctor-index-node-db-missing = The index { $dir } is empty and there is no node database at { $node } (has the node never started, or is db.location wrong?): the index waits until it exists.
doctor-index-not-built = [index] enabled is set, but this radixd was built without the index (feature "index"): there will be no index and no API.
doctor-health-up = The node answers and is up to date with the network.
doctor-health-other = The node answers, but its health is { $status }.
doctor-health-unreadable = The node answers its health check at { $url }, but with something that is not a health status. Is another program on that port?
doctor-health-unreachable = The node does not answer its health check at { $url }. Is it running?
# The mark between a number's whole part and its fraction.
decimal-mark = .
doctor-memory = Memory: { $total } GiB in all, { $available } GiB available, { $swap } GiB of swap in use.
doctor-memory-low = Less than 10% of memory is available ({ $available } of { $total } GiB). Lower the Java heap or other services, or add memory.
doctor-swap-high = More than half of the swap is in use ({ $swap } GiB): a swapping node falls behind. Add memory or lower the Java heap.
doctor-clock-synced = The clock is synchronised (NTP).
doctor-clock-unsynced = The clock is not synchronised: a validator with a wrong clock proposes late or is ignored. Enable NTP: timedatectl set-ntp true
doctor-clock-unknown = Could not tell whether the clock is synchronised (timedatectl did not answer). Make sure NTP or chrony runs.
doctor-p2p-listens = The node listens on the P2P port { $port }. From outside, check that the firewall lets peers reach it.
doctor-p2p-closed = Nothing listens on the P2P port { $port }: peers cannot connect. Check network.p2p.listen_port in the node's .config.
doctor-p2p-peers = P2P connections: { $out } outgoing, { $in } incoming.
doctor-p2p-no-inbound = No other node has connected in ({ $out } outgoing, none incoming): port { $port } is likely closed from the Internet by a firewall or NAT. A node others cannot reach does not relay for the network; open or forward the port.
doctor-files-ok = The node may open { $limit } files.
doctor-files-low = The node may open only { $limit } files; RocksDB needs at least { $min }. Set LimitNOFILE={ $min } in its systemd unit ("systemd unit" writes it).
doctor-files-unknown = Could not read the open-files limit of the node (process { $pid }). Run doctor as root or as the node's user.
storage-ledger = Ledger at { $path }: { $gb } GB free.
storage-ledger-unknown = The node's .config does not say where the ledger is (db.location).
storage-pruning-off = History pruning: no status at { $path }. Pruning is off, or the node has not run it yet.
storage-pruning-kept = History pruning keeps { $epochs } epochs; history is kept from version { $first }.
storage-pruning-no-permission = It waits for permission: radixd gives it once the exported copies of that history are verified.
storage-pruning-young = The ledger is younger than the kept window: nothing to prune yet.
storage-pruning-left = { $left } versions left to prune, up to version { $target }.
storage-pruning-done = Up to date: nothing below the window is left.
storage-pruning-last = Last pruning { $minutes } min ago: { $pruned } transactions in { $ms } ms.
storage-pruning-none-yet = Nothing pruned since the node started.
storage-pruning-stale = The pruner last ran { $minutes } min ago: is the node running with pruning on?
report-written = Report written to { $path } ({ $bytes } bytes). Addresses, keys and names are taken out; read it before you share it.
report-no-log = the service's journal could not be read: run as root or as a member of the systemd-journal group
report-no-metrics = the node's metrics did not answer
init-unknown-version = init does not know the node release { $version }. Known releases, with their sha256 pinned: { $known }.
init-no-unzip = The release comes as zip files and { $command } is not installed: install it (apt install unzip) and run init again.
init-bad-hash = The file downloaded from { $path } is not the published one: its sha256 does not match the pinned one. It was removed and nothing was installed from it.
init-no-tpm2 = --tpm2 was asked for, but { $command } cannot seal to a TPM2 here (no TPM2, its tss2 libraries, or systemd 250). Nothing more was done; run init without --tpm2 to seal with the machine's key only.
init-sealed-tpm2 = The keystore password is sealed to this machine's TPM2: a new board, a cleared TPM or a disk moved to another machine cannot open it, and the node then needs a new key.
init-other-network = { $path } is a node of another network: a second node on this machine must be of the same network, to share its ledger.
init-no-ledger = { $path } does not set db.location: the ledger a second node would share is unknown.
init-no-unit-user = { $path } does not say which user runs the node (User=): the second node must run as the owner of the shared ledger.
init-next-pair = Next: { $name } systemd start --type={ $type }. It shares the ledger of the node already here: starting one stops the other, and they never run at once. After a reboot the first node comes back.
systemd-no-type = This machine has no { $type } node installed by init. The types are full and validator.
init-shared-indexes = The shared ledger has its indexes { $state }, and the node never changes them on a ledger: run init without --indexes, or with --indexes={ $state }.
init-dist-not-for-user = The node's user cannot run { $path }/bin/core or read its libcorerust.so: a folder above it is private (for example another node's). Put the distribution where that user can reach it, or use --version.
init-no-dist = No node distribution at { $path }: it must hold bin/core.
init-no-library = The node's native library is missing: { $path }. Put libcorerust.so beside bin/ in the distribution.
init-open-folder = The node's user can change { $path }, and root would write the node's files there or in a folder inside, so that user could put others in their place. None of the node's files was written. Close the folder (chown root { $path } && chmod 0750 { $path }; what is inside stays as it is) and run init again.
init-shared-folder = Anybody can write in { $path }, so the node's user could put other files in the place of those root would write there. None of the node's files was written. Choose a folder that only root can change, such as --dir=/srv/radixd.
init-planted-link = { $path } is a link that root did not make: following it would give the node's user the folder it points to. Look at where it goes; then remove it, or make it root's (chown -h root: { $path }) if it is yours, and run init again.
init-exists = { $path } already exists: init never replaces an installation. For a node that babylon-nodecli runs, use import.
init-no-random = Could not read random bytes from { $path } for the keystore password.
step-failed = This step failed: { $command }. Run it as root (sudo); nothing after it was done.
init-left = Left by this run, remove it before trying again: { $path }
init-written = Written: { $path }
init-next-full = Next: { $name } systemd start. The node makes its key on the first start and syncs from the seed nodes.
init-next-validator = Next: { $name } systemd start. Once it is synced, { $name } key info gives the link to register the validator.
systemd-started = The node answers: { $status }. Follow it with { $name } status.
api-local = this machine only
api-open = OPEN to the network
api-no-node-config = radixd.toml does not say where the node's .config is ([java] config_file). Nothing was changed.
api-set-usage = Usage: api set <api> <IP[:port]> [--yes] [file]. Nothing was changed.
api-unknown = There is no API called { $api }: use core, system, prometheus, engine_state or metrics. Nothing was changed.
api-bad-address = { $address } is not an IP address or IP:port (names are not accepted, and the port cannot be 0). Nothing was changed.
api-unchanged = { $api } already listens on { $address }. Nothing was changed.
api-port-taken = Port { $port } is already used by { $owner }. Nothing was changed; choose another port.
api-open-needs-yes = { $api } would listen on { $address }, reachable from the network. Nothing was changed; repeat with --yes if that is what you want, and allow it in the firewall only for the machines that need it.
api-exposes-core = The Core API lets anyone who reaches it read the ledger and submit transactions, and heavy queries can slow the node.
api-exposes-system = The System API shows the node's internals: its peers, its configuration and its health.
api-exposes-prometheus = The Prometheus API shows the node's metrics, which reveal its load and its peers.
api-exposes-engine_state = The Engine State API lets anyone who reaches it read the ledger's state, and heavy queries can slow the node.
api-metrics-local-only = radixd's metrics only listen on this machine for now, until they can ask for a token. Nothing was changed; use 127.0.0.1 or ::1.
api-config-refused = { $path } would no longer be valid with that value. Nothing was changed.
api-set-done = { $api } will listen on { $address } ({ $path } changed, the previous file kept as { $path }.bak). Restart the node to apply it: sudo radix-cli systemd restart
api-health-followed = radixd now checks the node's health at { $url }, the System API's new address.
systemd-start-slow = The service started but the node does not answer at { $url } yet. Look at journalctl -u { $unit }.
systemd-service-down = The service { $unit } is not running. Nothing more to wait for; look at journalctl -u { $unit } -n 50 to see why.
systemd-node-stopped = The Java node stopped while starting, and radixd is restarting it. Nothing more to wait for; look at journalctl -u { $unit } -n 100 to see why (a full disk, a wrong path or the keystore password, say).
init-no-processor = There is no official node library for this processor ({ $arch }): the release has one for x86_64 and aarch64 on Linux. None of the node's files was written; give a distribution built for it with --dist.
run-reload-refused = The settings were not reloaded: { $reason } The node keeps running with the ones it has.
run-reload-applied = Reloaded: { $key } changed and applies now.
run-reload-pending = Reloaded. These settings changed in the file and apply after a restart (sudo radix-cli systemd restart): { $keys }. radix-cli status lists them.
run-reload-same = Reloaded: nothing changed.
status-pending-restart = Waiting for a restart: { $keys } (sudo radix-cli systemd restart).
config-set-reload = Apply it with sudo systemctl reload radixd: some settings apply at once, radix-cli status lists the ones that wait for a restart.
update-installed = Installed: { $version }
update-installed-unknown = Installed: unknown (the node does not answer at { $url }).
update-latest = Latest official release: { $version } ({ $date }).
update-latest-unknown = Could not ask GitHub for the latest release (no network, or GitHub refused).
update-up-to-date = Up to date.
update-available = An update is available: sudo radix-cli update apply { $version }
update-not-pinned = An update is available ({ $version }), but this radix-cli does not carry its checksums yet: update radix-cli first.
update-fork = The node runs the radixd fork: an official release replaces it and its improvements until the fork is rebuilt on that release.
update-usage = Usage: update check [file] | update apply <version> [--yes] [file]. Nothing was changed.
update-unknown-version = This radix-cli does not carry the checksums of { $version } (it knows { $known }). Nothing was changed.
update-already = The node already runs { $version } from { $path }. Nothing was changed.
update-library-elsewhere = The node loads its native library from { $path }, not from its distribution, so an update could leave the Java code and the library at different versions. Nothing was changed; make -Djava.library.path in { $env } start with the distribution's folder first.
update-validator-needs-yes = This is a validator: the update restarts it, about 10 seconds without proposals. Nothing was changed; repeat with --yes, best right after one of its proposals.
update-older-needs-yes = { $version } is older than the running version. Nothing was changed; repeat with --yes to go back to it.
update-other-running = { $unit }.service is running, and this node's service would stop it to start: only one of the two runs at a time. Nothing was changed. Update the running one ({ $path }), or stop it first.
update-not-for-user = The node's user cannot open { $path }. Nothing was switched; the release stays downloaded there.
update-done = Updated to { $version }; the node answers. The previous distribution stays in { $old }.
update-rolled-back = { $version } did not come back healthy, so the node is back on { $old }. What the restart said: { $reason }
update-rollback-failed = { $version } did not come back healthy, and going back failed too ({ $reason }). Put it back by hand: dist_dir = { $old } in { $path }, and the same folder in -Djava.library.path in { $env }; then sudo radix-cli systemd restart.
update-half-written = Could not write { $path }, and { $env } could not be put back: the Java code and the native library are now of different versions. Do not restart the node before setting dist_dir in { $path } and the folder of -Djava.library.path in { $env } to { $old }.
update-not-a-service = { $path } is not run by a radixd unit (/etc/radixd/radixd.toml, full.toml or validator.toml), so update cannot restart it. Nothing was changed.
release-not-on-network = The node release { $version } cannot join { $network }: that network was started again with a genesis the release does not know. Nothing was changed.
snapshot-usage = Usage: ledger snapshot create <folder> --yes [file] | ledger snapshot verify <manifest> | ledger snapshot fetch --from=https://…|file:///… [--sha256=HEX] [--yes] [file]. Nothing was changed.
snapshot-not-a-service = { $path } is not run by a radixd unit (/etc/radixd/radixd.toml, full.toml or validator.toml), so its node cannot be stopped and started for a snapshot. Nothing was changed.
snapshot-no-node-config = { $path } does not say where the node's .config is ([java] config_file), so the ledger cannot be found. Nothing was changed.
snapshot-no-ledger = { $path } does not set db.location, so the ledger cannot be found. Nothing was changed.
snapshot-bad-folder = { $path } is not an existing folder outside the ledger. Nothing was changed.
snapshot-needs-program = This needs { $program }, which is not installed: sudo apt install { $program }. Nothing was changed.
snapshot-no-room = { $path } has no room for it: about { $gb } GB are needed. Nothing was changed.
snapshot-no-tip = The node does not answer on its Core and System APIs, so the snapshot's version and state root cannot be recorded. Start it and try again; nothing was changed.
snapshot-node-stopped = The node of { $path } is not running, so its state cannot be recorded. If another node of this machine shares its ledger and is running, give that one's configuration; otherwise start this one. Nothing was changed.
snapshot-create-needs-yes = A coherent copy needs the node stopped while it is packed (minutes on a small ledger, hours on mainnet). Nothing was changed; repeat with --yes.
snapshot-pack-failed = Packing the database failed (a full disk, say); the partial archive was removed and the node started again.
snapshot-wal-in-use = Nothing was packed: another process still has the node database in { $path }/state_manager open (its LOCK is held), so the stopped service is not the only user of it. Stop that process and try again.
snapshot-wal-conflict = Nothing was packed: a write-ahead log is both in { $path }/state_manager/wal and in { $path }/state_manager, and only you can tell which copy is current. Move the stale one away and try again.
snapshot-wal-unread = Nothing was packed: the write-ahead log files of { $path }/state_manager could not be looked at or moved ({ $reason }).
snapshot-write-failed = The archive is ready, but its manifest could not be written to { $path }.
snapshot-created = Snapshot of version { $version } ready: { $path } ({ $gb } GB packed). The node was stopped { $seconds } s.
snapshot-bad-manifest = { $value } is not a snapshot manifest this radix-cli reads. Nothing was changed.
snapshot-bad-archive = { $value } is not an archive this radix-cli unpacks (.tar.zst, .tar.lz4 or .tar.gz). Nothing was changed.
snapshot-bad-sha256 = The sha256 of { $value } is not the expected one: it is damaged or not the one published. It was not used.
snapshot-foreign-entry = The archive holds { $value }, outside the node's database (state_manager). It was not used: a snapshot must never carry peers, the safety store, keys or settings.
snapshot-verified = { $path } matches its manifest and holds only the database: { $network }, version { $version }.
snapshot-other-network = That snapshot is for { $value }, not for this node's network. Nothing was changed.
snapshot-needs-sha256 = { $value } has no manifest: give its sha256 with --sha256=HEX, from whoever publishes it. Nothing was changed.
snapshot-download-failed = Downloading { $value } failed. Nothing was changed.
snapshot-folder-closed = { $path } was not made by { $user }, the node's user, who downloads the snapshot there and cannot write in it. Nothing was changed. Hand it over with: chown -R { $user } { $path } and repeat.
snapshot-fetched = { $path } is verified. To put it in place of the database in { $ledger }, repeat with --yes: the node stops while it is unpacked, and its address_book and consensus_safety_store stay as they are.
snapshot-install-failed = { $reason } The previous database was put back. Nothing else was changed.
snapshot-installed = The snapshot is in place and the node answers. The previous database stays in { $old }: remove it when you no longer need it.
snapshot-installed-stopped = The snapshot is in place; the node was stopped and stays stopped (start it with radix-cli { $start }). The previous database stays in { $old }.
snapshot-rolled-back = The node did not come back healthy on the snapshot, so the previous database is back. The snapshot stays in { $failed }. What the start said: { $reason }
snapshot-rollback-failed = { $reason } Putting the previous database back failed, so the node was not started again. By hand: stop the node, move { $state } away if it is there, move { $old } to { $state }, and start the node.
snapshot-unpack-failed = Unpacking the snapshot failed.
snapshot-not-stopped = The node could not be stopped, so its database was not touched. Nothing was changed. What the stop said: { $reason }
snapshot-in-use = The database in { $state } was not touched: another process has it open (its LOCK is held), or that could not be checked ({ $reason }). It may be the other node that shares this ledger, or one started by hand. Stop it and try again.
snapshot-not-moved = { $state } could not be moved aside (is it a mount point?), so it was left where it is. Nothing was changed.
snapshot-back-not-started = The snapshot was not kept and the previous database is in { $state }, but the node did not start again on it. What the start said: { $reason }
keystore-prompt = Keystore password of the radixd node:
init-ask-password = The keystore password is typed at each start, never kept: radix-cli systemd start asks for it here; after a reboot, answer with sudo systemd-tty-ask-password-agent. The first start makes the key with the password typed then, so type it carefully.
systemd-no-password = The service { $unit } did not ask for the keystore password within a minute, or the answer was not given. Look at journalctl -u { $unit } -n 50.
run-no-prompt = { $path } has the keystore password typed at each start, but radixd was not started by the unit that asks for it. Start it from the unit "radix-cli systemd unit" prints.
