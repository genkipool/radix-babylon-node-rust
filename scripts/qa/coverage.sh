#!/usr/bin/env bash
# Line coverage: 100 % in the pure decision crates, a floor that only rises elsewhere, and 100 %
# of the lines added or changed since scripts/qa/coverage-base.txt (new_code_coverage.py).
# The process shells (main.rs) are left out: they only read the world and print.
set -uo pipefail
export LC_ALL=C
ulimit -c 0
cd "$(dirname "$0")/../.." || exit 1
PURE=(config i18n supervisor admin-core mcp ingest ledger-types)
GLOBAL_MIN=95
OUT=target/qa/coverage; mkdir -p "$OUT"
# Same isolation as the tests: no route out, loopback up for the local fake servers.
loopback() {
    if unshare -rn true 2>/dev/null; then
        unshare -rn sh -c 'ip link set lo up && exec "$@"' -- "$@"
    else
        "$@"
    fi
}
python3 scripts/qa/fresh_objects.py --self-test || exit 1
touch "$OUT/started"
loopback cargo llvm-cov --workspace --all-features --ignore-filename-regex '(main|tests)\.rs$' \
    --summary-only --json --output-path "$OUT/coverage.json" >"$OUT/run.log" 2>&1 \
    || { echo "coverage run failed (see $OUT/run.log)" >&2; grep -E '^(test .* FAILED|failures:|---- )' "$OUT/run.log" | head -20 >&2; exit 1; }
cargo llvm-cov report --ignore-filename-regex '(main|tests)\.rs$' --summary-only | tee "$OUT/summary.txt"
cargo llvm-cov report --ignore-filename-regex '(main|tests)\.rs$' --lcov --output-path "$OUT/lcov.info" \
    >/dev/null 2>&1 || { echo "lcov report failed" >&2; exit 1; }
fail=0
# Every binary and profile the report read must come from this run (see fresh_objects.py).
cargo llvm-cov report -v --ignore-filename-regex '(main|tests)\.rs$' --summary-only 2>&1 \
    | python3 scripts/qa/fresh_objects.py "$OUT/started" target/llvm-cov-target || fail=1
for c in "${PURE[@]}"; do
    pct=$(jq -r --arg c "/crates/$c/" '[.data[0].files[] | select(.filename | contains($c)) | .summary.lines]
        | (map(.covered) | add) as $cov | (map(.count) | add) as $n | if $n == 0 then 100 else ($cov * 100 / $n) end' "$OUT/coverage.json")
    printf '  %-8s %6.2f %% lines (need 100)\n' "$c" "$pct"
    awk -v p="$pct" 'BEGIN { exit !(p < 100) }' && fail=1
done
total=$(jq -r '.data[0].totals.lines.percent' "$OUT/coverage.json")
printf '  total    %6.2f %% lines (floor %d)\n' "$total" "$GLOBAL_MIN"
awk -v p="$total" -v m="$GLOBAL_MIN" 'BEGIN { exit !(p < m) }' && fail=1
python3 scripts/qa/new_code_coverage.py "$OUT/lcov.info" || fail=1
exit $fail
