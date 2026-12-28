#!/usr/bin/env bash
# Every QA gate, in the order CI runs them (CI splits them in parts: QA_GROUP below), leaving
# target/qa/report.json.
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
# Where `cargo install` puts the tools of the gates: a service's or a job's PATH may lack it.
export PATH="$PATH:${CARGO_HOME:-$HOME/.cargo}/bin"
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
    RADIXD_REAL_DATA=${real_data:-../radixd-lab/real-data} \
        RADIXD_RECORDINGS=${recordings:-../gateway-recordings} ./scripts/qa/real-data-tests.sh
}

# QA_GROUP runs one part, so CI can run the parts side by side (.github/workflows/qa.yml):
# lint, tests, coverage, or local (the gate whose data lives outside the repository). The default,
# all, runs every gate; only a report with "group":"all" says the whole QA passed.
group=${QA_GROUP:-all}
case "$group" in all|lint|tests|coverage|local) ;; *) echo "QA_GROUP: unknown group '$group'" >&2; exit 2;; esac
part() { [ "$group" = all ] || [ "$group" = "$1" ]; }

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

lock_files() {
    local folder failed=0
    for folder in . fuzz; do
        (cd "$folder" && cargo metadata --locked --format-version 1 >/dev/null) || failed=1
    done
    return "$failed"
}

mkdir -p target/qa
fail=0
part lint     && { step "Formatting"        cargo fmt --all --check || fail=1; }
# A change of version has to reach the lock file of the fuzzing crates too, a workspace of their own.
part lint     && { step "Lock files"        lock_files || fail=1; }
part lint     && { step "Lints inherited"   ./scripts/qa/lints-inherit.sh || fail=1; }
# Every warning fails, in both builds: with everything, and the validator's, without the index.
part lint     && { step "Clippy"            cargo clippy -q --all-targets --all-features -- -D warnings || fail=1; }
part lint     && { step "Clippy, no index"  cargo clippy -q -p radix-babylon-node-rust --no-default-features --all-targets -- -D warnings || fail=1; }
part lint     && { step "Language debt"     ./scripts/qa/i18n-budget.sh || fail=1; }
part tests    && { step "Tests"             ./scripts/qa/hermetic-tests.sh || fail=1; }
part coverage && { step "Coverage"          ./scripts/qa/coverage.sh || fail=1; }
part lint     && { step "Metrics"           ./scripts/qa/metrics.sh || fail=1; }
part lint     && { step "Copied code"       python3 -I ./scripts/qa/clones.py || fail=1; }
part lint     && { step "Table layouts"     python3 -I ./scripts/qa/table-layouts.py || fail=1; }
part lint     && { step "Architecture"      python3 -I ./scripts/qa/architecture.py || fail=1; }
# Broken or private intra-doc links fail; undocumented public items fail in "Clippy".
part lint     && { step "Docs"              env RUSTDOCFLAGS="-D rustdoc::all" cargo doc --no-deps --workspace --all-features -q || fail=1; }
part lint     && { step "Doc links"         python3 -I ./scripts/qa/doc-links.py || fail=1; }
part lint     && { step "Config docs"       python3 -I ./scripts/qa/config-docs.py || fail=1; }
part lint     && { step "Unsafe"            ./scripts/qa/unsafe-budget.sh || fail=1; }
part lint     && { step "Leaks"             ./scripts/qa/leaks.sh || fail=1; }
part lint     && { step "Supply chain"      ./scripts/qa/supply-chain.sh || fail=1; }
part lint     && { step "Unused deps"       cargo machete || fail=1; }
part lint     && { step "Secrets"           ./scripts/qa/secrets.sh || fail=1; }
part lint     && { step "Personal data"     ./scripts/qa/no-personal-data.sh || fail=1; }
part lint     && { step "Tracked files"     ./scripts/qa/tracked-files.sh || fail=1; }
part lint     && { step "Anti-stubs"        ./scripts/qa/anti-stubs.sh || fail=1; }
part lint     && { step "Conformance"       ./scripts/qa/pending.sh conformance || fail=1; }
part tests    && { step "Memory budget"     ./scripts/qa/memory.sh || fail=1; }
part local    && { step "Real node data"    real_data_tests || fail=1; }
part lint     && { step "Model checking"    ./scripts/qa/kani.sh || fail=1; }
part lint     && { step "Parity"            ./scripts/qa/pending.sh parity || fail=1; }
part lint     && { step "Performance"       ./scripts/qa/pending.sh benches || fail=1; }

commit=$(git rev-parse --verify -q HEAD || echo none)
clean=$([ -z "$(git status --porcelain 2>/dev/null)" ] && echo true || echo false)
passed=$([ "$fail" = 0 ] && echo true || echo false)
list=$(IFS=,; echo "${gates[*]}")
printf '{"commit":"%s","clean":%s,"at":"%s","group":"%s","passed":%s,"gates":[%s]}\n' \
    "$commit" "$clean" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$group" "$passed" "$list" >target/qa/report.json

echo
if [ "$fail" = 0 ]; then echo "ALL GATES PASSED (group $group)."; else echo "SOME GATES FAILED. Fix the code, not the gate." >&2; fi
exit $fail
