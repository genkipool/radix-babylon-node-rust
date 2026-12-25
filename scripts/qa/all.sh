#!/usr/bin/env bash
# Every QA gate, in the order CI runs them, leaving target/qa/report.json.
# A release is cut only from a commit whose report is all green on a clean tree.
#
# Gates whose subject does not exist yet (no recorded cases, no benchmarks, no ported unit) say so
# and are reported with "applicable":false: present and wired, never silently green.
# Mutation testing runs before each phase gate and on a schedule (scripts/qa/mutants.sh), as do
# fuzzing (fuzz.sh) and Miri (miri.sh); sanitizers and Quint join them in Block B. The tests on real
# node data need RADIXD_REAL_DATA (or ../radixd-lab/real-data): without it that gate fails.
set -uo pipefail
export LC_ALL=C
ulimit -c 0
cd "$(dirname "$0")/../.." || exit 1

# `radixd` reads every RADIXD_* variable as a setting and refuses one it does not know, so a data
# path exported for the real-data gate would stop every test that starts `radixd run`. Keep the two
# data paths for that gate only and clear the rest.
real_data=${RADIXD_REAL_DATA:-}
recordings=${RADIXD_RECORDINGS:-}
for var in $(compgen -e | grep '^RADIXD_'); do
    echo "QA clears $var from the environment (radixd would read it as a setting)"
    unset "$var"
done
real_data_tests() {
    # Its data lives outside the repository: the full QA before a release runs it, GitHub cannot.
    if [ "${GITHUB_ACTIONS:-}" = true ] && [ -z "$real_data" ]; then
        echo "NOT YET APPLICABLE: the data of real nodes is not on this machine"
        return 0
    fi
    RADIXD_REAL_DATA=${real_data:-../radixd-lab/real-data} \
        RADIXD_RECORDINGS=${recordings:-../gateway-recordings} ./scripts/qa/real-data-tests.sh
}

gates=()
step() {
    local name="$1"; shift
    printf '\n══ %s ══\n' "$name"
    local out status applicable=true
    out=$("$@" 2>&1); status=$?
    printf '%s\n' "$out"
    grep -q '^NOT YET APPLICABLE' <<<"$out" && applicable=false
    gates+=("{\"gate\":\"$name\",\"ok\":$([ $status = 0 ] && echo true || echo false),\"applicable\":$applicable}")
    return $status
}

export CLIPPY_JSON="$PWD/target/qa/clippy.json"
mkdir -p target/qa
clippy_once() {
    cargo clippy --all-targets --all-features --message-format=json >"$CLIPPY_JSON"
    local status=$?
    jq -rR 'fromjson? | select(.reason == "compiler-message") | .message.rendered' "$CLIPPY_JSON"
    return $status
}

fail=0
step "Formatting"        cargo fmt --all --check || fail=1
step "Lints inherited"   ./scripts/qa/lints-inherit.sh || fail=1
step "Clippy"            clippy_once || fail=1
# The validator's build, without the index: it must stay warning-free too.
step "Clippy, no index"  cargo clippy -q -p radix-babylon-node-rust --no-default-features --all-targets -- -D warnings || fail=1
step "Lint debt"         ./scripts/qa/lint-budget.sh || fail=1
step "Language debt"     ./scripts/qa/i18n-budget.sh || fail=1
step "Tests"             ./scripts/qa/hermetic-tests.sh || fail=1
step "Coverage"          ./scripts/qa/coverage.sh || fail=1
step "Metrics"           ./scripts/qa/metrics.sh || fail=1
step "Unsafe"            ./scripts/qa/unsafe-budget.sh || fail=1
step "Leaks"             ./scripts/qa/leaks.sh || fail=1
step "Supply chain"      ./scripts/qa/supply-chain.sh || fail=1
step "Unused deps"       cargo machete || fail=1
step "Secrets"           ./scripts/qa/secrets.sh || fail=1
step "Personal data"     ./scripts/qa/no-personal-data.sh || fail=1
step "Tracked files"     ./scripts/qa/tracked-files.sh || fail=1
step "Anti-stubs"        ./scripts/qa/anti-stubs.sh || fail=1
step "Conformance"       ./scripts/qa/pending.sh conformance || fail=1
step "Memory budget"     ./scripts/qa/memory.sh || fail=1
step "Real node data"    real_data_tests || fail=1
step "Model checking"    ./scripts/qa/kani.sh || fail=1
step "Parity"            ./scripts/qa/pending.sh parity || fail=1
step "Performance"       ./scripts/qa/pending.sh benches || fail=1

commit=$(git rev-parse --verify -q HEAD || echo none)
clean=$([ -z "$(git status --porcelain 2>/dev/null)" ] && echo true || echo false)
passed=$([ "$fail" = 0 ] && echo true || echo false)
list=$(IFS=,; echo "${gates[*]}")
printf '{"commit":"%s","clean":%s,"at":"%s","passed":%s,"gates":[%s]}\n' \
    "$commit" "$clean" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$passed" "$list" >target/qa/report.json

echo
if [ "$fail" = 0 ]; then echo "ALL GATES PASSED."; else echo "SOME GATES FAILED. Fix the code, not the gate." >&2; fi
exit $fail
