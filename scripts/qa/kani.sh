#!/usr/bin/env bash
# Model checking with Kani (needs `cargo install kani-verifier && cargo kani setup`): the vault
# balance arithmetic, over every pair of balances the engine can write.
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
command -v cargo-kani >/dev/null || { echo "  Kani not installed: skipped"; exit 0; }
out=$(cargo kani -p radixd-ingest 2>&1); rc=$?
grep -E '^Checking harness|VERIFICATION|Failed Checks|Complete -' <<<"$out"
exit $rc
