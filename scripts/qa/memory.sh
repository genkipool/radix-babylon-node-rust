#!/usr/bin/env bash
# Memory gate: growth tests (dhat: repeated admin requests, metrics pages and MCP lines
# leave no live bytes behind) and radixd's own budget (resident memory under a ceiling and flat
# under steady admin and metrics load). The 7-day endurance runs of the Java node are separate.
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
fail=0
cargo test -q -p radixd-admin-core -p radixd-mcp --test growth || fail=1
out=$(cargo test -q -p radix-babylon-node-rust --test memory_budget -- --nocapture 2>&1); rc=$?
grep -E 'radixd RSS|test result|panicked|over the|grew from' <<<"$out"
# A test that did not build or was killed says why nowhere else.
[ "$rc" = 0 ] || { fail=1; echo "  memory_budget failed (exit $rc):" >&2; tail -40 <<<"$out" >&2; }
[ "$fail" = 0 ] && echo "  no growth; radixd within its budget"
exit $fail
