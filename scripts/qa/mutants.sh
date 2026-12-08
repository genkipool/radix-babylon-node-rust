#!/usr/bin/env bash
# Mutation testing (plan §4.2): every surviving mutant of the pure crates and of the cli files that
# decide or check what a caller may do is a missing test. Too slow for every push: run it before a
# phase gate and on a schedule. Exit 0 only when no mutant is missed. Output in target/mutants.
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
command -v cargo-mutants >/dev/null || { echo "needs cargo-mutants (cargo install --locked cargo-mutants)" >&2; exit 2; }
out=target/mutants
mkdir -p "$out"
status=0
echo "== pure crates =="
cargo mutants --no-shuffle -o "$out/pure" \
    -p radixd-supervisor -p radixd-admin-core -p radixd-mcp -p radixd-config || status=1
echo "== cli: authorisation, audit, snapshot checks, launch, reload, WAL layout =="
cargo mutants --no-shuffle -o "$out/cli" -p radix-babylon-node-rust \
    -f crates/cli/src/admin_actions.rs -f crates/cli/src/snapshot_manifest.rs \
    -f crates/cli/src/launch.rs -f crates/cli/src/reload.rs -f crates/cli/src/wal_layout.rs || status=1
exit $status
