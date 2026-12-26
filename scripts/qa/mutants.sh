#!/usr/bin/env bash
# Mutation testing: every surviving mutant of the pure crates and of the cli files that
# decide or check what a caller may do is a missing test. Too slow for every push: run it before a
# phase gate and on a schedule. Exit 0 only when no mutant is missed; a mutant that makes the
# tests hang (a timeout) counts as caught. Output in target/mutants.
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
command -v cargo-mutants >/dev/null || { echo "needs cargo-mutants (cargo install --locked cargo-mutants)" >&2; exit 2; }
out=target/mutants
mkdir -p "$out"
status=0
# A test that cargo-mutants times out is killed, but the radixd it started (a mutant may never stop)
# and that radixd's fake Java node live on as orphans. Stop whatever still runs from the mutants'
# scratch copies of the tree, and the fake nodes under the tests' temporary folders, on any exit.
cleanup() {
    pkill -f '^/tmp/cargo-mutants-radix-babylon-node-rust-[^ ]*/target/' 2>/dev/null
    pkill -f '^/bin/sh /tmp/\.tmp[^/ ]*/bin/core -config=' 2>/dev/null
    return 0
}
trap cleanup EXIT
echo "== pure crates =="
cargo mutants --no-shuffle -j "${MUTANTS_JOBS:-2}" -o "$out/pure" \
    -p radixd-supervisor -p radixd-admin-core -p radixd-mcp -p radixd-config \
    -p radixd-manifest -e crates/manifest/src/test_support.rs
echo "== cli: authorisation, audit, snapshot checks and swap, update, init, install, node user, doctor, launch, reload, WAL layout, admin socket, service loop =="
cargo mutants --no-shuffle -j "${MUTANTS_JOBS:-2}" -o "$out/cli" -p radix-babylon-node-rust \
    -f crates/cli/src/admin_actions.rs -f crates/cli/src/snapshot_manifest.rs \
    -f crates/cli/src/launch.rs -f crates/cli/src/reload.rs -f crates/cli/src/wal_layout.rs \
    -f crates/cli/src/admin_server.rs -f crates/cli/src/shell.rs -f crates/cli/src/shell_ops.rs \
    -f crates/cli/src/service_rules.rs -f crates/cli/src/snapshot_cmd.rs \
    -f crates/cli/src/snapshot_fetch.rs -f crates/cli/src/update_cmd.rs \
    -f crates/cli/src/update_files.rs -f crates/cli/src/whole_file.rs -f crates/cli/src/safe_folder.rs \
    -f crates/cli/src/init_cmd.rs -f crates/cli/src/doctor_cmd.rs -f crates/cli/src/doctor_env.rs \
    -f crates/cli/src/node_user.rs -f crates/cli/src/install.rs
for run in pure cli; do
    missed="$out/$run/mutants.out/missed.txt"
    [ -f "$out/$run/mutants.out/outcomes.json" ] || { echo "no result for $run" >&2; status=1; continue; }
    if [ -s "$missed" ]; then
        echo "missed mutants ($run):" >&2; cat "$missed" >&2; status=1
    fi
done
exit $status
